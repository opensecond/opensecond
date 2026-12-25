import Foundation
import UserNotifications

/// Intercepts remote push notifications carrying room/message metadata and appends a bounded,
/// whitelisted JSONL pre-hydration record into the shared App Group container so the main app
/// can render incoming messages into its SQLite mirror at frame 0 before network sync completes.
final class NotificationService: UNNotificationServiceExtension {
    private static let schemaVersion = 1
    private static let appGroupInfoKey = "OpenSecondAppGroup"
    private static let preHydrationFolder = "prehydration"
    private static let preHydrationFileName = "pending-messages.jsonl"
    private static let maxRecordBytes = 32 * 1024
    private static let maxTextChars = 16_384
    private static let maxIdChars = 256
    private static let maxFileBytes = 512 * 1024
    private static let maxLines = 200
    private static let allowedSenderKinds: Set<String> = ["assistant", "owner", "event"]

    private let deliveryLock = NSLock()
    private var delivered = false
    private var contentHandler: ((UNNotificationContent) -> Void)?
    private var fallbackContent: UNNotificationContent?

    override func didReceive(
        _ request: UNNotificationRequest,
        withContentHandler contentHandler: @escaping (UNNotificationContent) -> Void
    ) {
        deliveryLock.lock()
        self.contentHandler = contentHandler
        self.fallbackContent = request.content
        self.delivered = false
        deliveryLock.unlock()

        if let record = Self.extractRecord(from: request.content) {
            Self.stagePreHydrationRecord(record)
        }

        // Always deliver the original unmodified notification content within the NSE time budget.
        deliverOnce(request.content)
    }

    override func serviceExtensionTimeWillExpire() {
        deliveryLock.lock()
        let content = fallbackContent
        deliveryLock.unlock()
        if let content {
            deliverOnce(content)
        }
    }

    private func deliverOnce(_ content: UNNotificationContent) {
        deliveryLock.lock()
        guard !delivered, let handler = contentHandler else {
            deliveryLock.unlock()
            return
        }
        delivered = true
        contentHandler = nil
        fallbackContent = nil
        deliveryLock.unlock()
        handler(content)
    }

    private static func resolveAppGroupId() -> String? {
        if let configured = Bundle.main.object(forInfoDictionaryKey: appGroupInfoKey) as? String {
            let trimmed = configured.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                return trimmed
            }
        }
        guard let bundleId = Bundle.main.bundleIdentifier, !bundleId.isEmpty else {
            return nil
        }
        let mainId: String
        if bundleId.hasSuffix(".NotificationServiceExtension") {
            mainId = String(bundleId.dropLast(".NotificationServiceExtension".count))
        } else if bundleId.hasSuffix(".NotificationService") {
            mainId = String(bundleId.dropLast(".NotificationService".count))
        } else {
            mainId = bundleId
        }
        return mainId.isEmpty ? nil : "group.\(mainId)"
    }

    private static func nonEmptyBounded(_ raw: Any?, maxChars: Int = maxIdChars) -> String? {
        guard let text = raw as? String else { return nil }
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        guard !trimmed.unicodeScalars.contains(where: { CharacterSet.controlCharacters.contains($0) }) else {
            return nil
        }
        if trimmed.count <= maxChars {
            return trimmed
        }
        return String(trimmed.prefix(maxChars))
    }

    private static func parsePositiveInt(from userInfo: [AnyHashable: Any], keys: [String]) -> Int64? {
        for key in keys {
            if let num = userInfo[key] as? NSNumber {
                // Reject booleans bridged as NSNumber.
                if CFGetTypeID(num) == CFBooleanGetTypeID() { continue }
                let doubleVal = num.doubleValue
                if doubleVal.isFinite && doubleVal.rounded() == doubleVal && doubleVal > 0 && doubleVal <= 9_007_199_254_740_991 {
                    return num.int64Value
                }
            }
            if let str = userInfo[key] as? String,
               let parsed = Int64(str.trimmingCharacters(in: .whitespacesAndNewlines)),
               parsed > 0 {
                return parsed
            }
        }
        return nil
    }

    private static func parseString(from userInfo: [AnyHashable: Any], keys: [String], maxChars: Int = maxIdChars) -> String? {
        for key in keys {
            if let value = nonEmptyBounded(userInfo[key], maxChars: maxChars) {
                return value
            }
        }
        return nil
    }

    private static func parseText(from userInfo: [AnyHashable: Any], fallbackBody: String) -> String {
        for key in ["message_text", "body_text", "text"] {
            if let text = userInfo[key] as? String {
                return text.count <= maxTextChars ? text : String(text.prefix(maxTextChars))
            }
        }
        return fallbackBody.count <= maxTextChars ? fallbackBody : String(fallbackBody.prefix(maxTextChars))
    }

    private static func parseBool(from userInfo: [AnyHashable: Any], keys: [String]) -> Bool {
        for key in keys {
            if let flag = userInfo[key] as? Bool {
                return flag
            }
            if let num = userInfo[key] as? NSNumber, CFGetTypeID(num) == CFBooleanGetTypeID() {
                return num.boolValue
            }
        }
        return false
    }

    private static func isoTimestampNow() -> String {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter.string(from: Date())
    }

    /// Whitelists only safe room/message fields and discards tokens, credentials, and unknown metadata.
    private static func extractRecord(from content: UNNotificationContent) -> [String: Any]? {
        let userInfo = content.userInfo
        guard let roomId = parsePositiveInt(from: userInfo, keys: ["room_id", "roomId", "room"]),
              let messageId = parsePositiveInt(from: userInfo, keys: ["message_id", "messageId", "msg_id"]) else {
            return nil
        }

        let serverId = parseString(from: userInfo, keys: ["server_id", "serverId", "machine_id", "machineId"])
        let rawSenderKind = parseString(from: userInfo, keys: ["sender_kind", "senderKind"], maxChars: 32)?.lowercased()
        let senderKind = rawSenderKind.flatMap { allowedSenderKinds.contains($0) ? $0 : nil } ?? "assistant"
        let createdAt = parseString(from: userInfo, keys: ["created_at", "createdAt", "at"], maxChars: 64) ?? isoTimestampNow()
        let text = parseText(from: userInfo, fallbackBody: content.body)

        var record: [String: Any] = [
            "schemaVersion": schemaVersion,
            "roomId": roomId,
            "messageId": messageId,
            "text": text,
            "createdAt": createdAt,
            "senderKind": senderKind,
        ]
        if let serverId { record["serverId"] = serverId }
        if let authorAgentId = parseString(from: userInfo, keys: ["author_agent_id", "authorAgentId", "agent_id"]) {
            record["authorAgentId"] = authorAgentId
        }
        if let authorName = parseString(from: userInfo, keys: ["author_name", "authorName"]) {
            record["authorName"] = authorName
        }
        if let clientId = parseString(from: userInfo, keys: ["client_id", "clientId"]) {
            record["clientId"] = clientId
        }
        if let roomName = parseString(from: userInfo, keys: ["room_name", "roomName"]) {
            record["roomName"] = roomName
        }
        if parseBool(from: userInfo, keys: ["is_guest_authored", "isGuestAuthored"]) {
            record["isGuestAuthored"] = true
        }
        return record
    }

    private static func stagePreHydrationRecord(_ record: [String: Any]) {
        guard let groupId = resolveAppGroupId(),
              let containerURL = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: groupId),
              let jsonData = try? JSONSerialization.data(withJSONObject: record, options: []),
              jsonData.count + 1 <= maxRecordBytes,
              let newLine = String(data: jsonData, encoding: .utf8) else {
            return
        }

        let directoryURL = containerURL.appendingPathComponent(preHydrationFolder, isDirectory: true)
        let fileURL = directoryURL.appendingPathComponent(preHydrationFileName, isDirectory: false)
        let coordinator = NSFileCoordinator(filePresenter: nil)
        var coordinationError: NSError?

        coordinator.coordinate(writingItemAt: fileURL, options: .forMerging, error: &coordinationError) { coordinatedURL in
            let fileManager = FileManager.default
            do {
                try fileManager.createDirectory(at: directoryURL, withIntermediateDirectories: true, attributes: nil)
                var lines: [String] = []
                if let existing = try? Data(contentsOf: coordinatedURL),
                   existing.count <= maxFileBytes * 2,
                   let existingText = String(data: existing, encoding: .utf8) {
                    lines = existingText.split(whereSeparator: \.isNewline).map(String.init).filter { !$0.isEmpty }
                }
                lines.append(newLine)
                if lines.count > maxLines {
                    lines = Array(lines.suffix(maxLines))
                }
                var payload = lines.joined(separator: "\n") + "\n"
                while payload.utf8.count > maxFileBytes && lines.count > 1 {
                    lines.removeFirst()
                    payload = lines.joined(separator: "\n") + "\n"
                }
                if let outData = payload.data(using: .utf8), outData.count <= maxFileBytes {
                    try outData.write(to: coordinatedURL, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
                }
            } catch {
                // Never stall or fail notification delivery if App Group storage is temporarily unavailable.
            }
        }
    }
}
