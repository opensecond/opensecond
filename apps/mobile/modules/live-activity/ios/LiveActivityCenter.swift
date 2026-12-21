#if canImport(ActivityKit)
import ActivityKit
import Foundation

/// The app's live activities, one per key: `task-<id>` for a task's work, `room-<id>` for a turn in a room (the keys the
/// server pushes by, `crates/opensecond-core/src/live_activity.rs`).
///
/// Some are started here while the app is in front, others by the server's push while it is closed: iOS then launches
/// the app in the background, and `watch` hands on the new activity's token.
@available(iOS 16.2, *)
final class LiveActivityCenter: @unchecked Sendable {
  typealias OneActivity = Activity<OpenSecondActivityAttributes>
  typealias State = OpenSecondActivityAttributes.ContentState

  static let shared = LiveActivityCenter()

  /// How long an activity goes without news before the widget shows it as out of date (the server's `STALE_AFTER`).
  private static let staleAfter: TimeInterval = 60 * 60

  /// Guards everything below.
  private let lock = NSLock()
  private var emit: ((String, [String: Any]) -> Void)?
  private var watching = false
  /// The ids of the activities whose tokens and end are followed.
  private var followed: Set<String> = []
  /// The ids of the activities the app itself ended: their going isn't yours.
  private var leaving: Set<String> = []

  private init() {}

  /// The build has the widget extension that draws the activities. One signed without it takes none: the system would
  /// keep them, and announce the server's, with nothing to show.
  private static let drawn: Bool = {
    guard let folder = Bundle.main.builtInPlugInsURL,
      let plugIns = try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)
    else { return false }
    return plugIns.contains { plugIn in
      let point = Bundle(url: plugIn)?.object(forInfoDictionaryKey: "NSExtension") as? [String: Any]
      return point?["NSExtensionPointIdentifier"] as? String == "com.apple.widgetkit-extension"
    }
  }()

  var enabled: Bool {
    Self.drawn && ActivityAuthorizationInfo().areActivitiesEnabled
  }

  var keys: [String] {
    shown.map { Self.key(of: $0.attributes) }
  }

  @available(iOS 17.2, *)
  var startToken: String? {
    Self.drawn ? OneActivity.pushToStartToken.map(Self.hex) : nil
  }

  func token(of key: String) -> String? {
    activity(key)?.pushToken.map(Self.hex)
  }

  // MARK: Showing and ending

  func show(attributes: String, state: String) async throws -> Bool {
    let attributes = try Self.read(OpenSecondActivityAttributes.self, attributes)
    let state = try Self.read(State.self, state)
    let content = Self.content(state)
    if let running = activity(Self.key(of: attributes)) {
      await running.update(content)
      return true
    }
    guard enabled else { return false }
    do {
      follow(try OneActivity.request(attributes: attributes, content: content, pushType: .token))
      return true
    } catch {
      // A build signed without push gets no token: the activity still shows, updated only while the app is open.
      guard let quiet = try? OneActivity.request(attributes: attributes, content: content, pushType: nil) else {
        return false
      }
      follow(quiet)
      return true
    }
  }

  func end(key: String, state: String?, keepSeconds: Double) async throws {
    let last = try state.map { try Self.content(Self.read(State.self, $0)) }
    let leaves: ActivityUIDismissalPolicy =
      keepSeconds > 0 ? .after(Date().addingTimeInterval(keepSeconds)) : .immediate
    for activity in OneActivity.activities where Self.key(of: activity.attributes) == key {
      leave(activity)
      await activity.end(last, dismissalPolicy: leaves)
    }
  }

  func endAll() async {
    for activity in OneActivity.activities {
      leave(activity)
      await activity.end(nil, dismissalPolicy: .immediate)
    }
  }

  // MARK: Watching

  /// Sends the tokens there are, then every change, to `emit`. Called again (a reload of the app's JavaScript), it only
  /// takes the new `emit` and sends the tokens again.
  func watch(_ emit: @escaping (String, [String: Any]) -> Void) {
    guard Self.drawn else { return }
    lock.lock()
    self.emit = emit
    let first = !watching
    watching = true
    lock.unlock()

    for activity in OneActivity.activities {
      if first {
        follow(activity)
      } else if let token = activity.pushToken {
        tell("onPushToken", ["key": Self.key(of: activity.attributes), "token": Self.hex(token)])
      }
    }
    if #available(iOS 17.2, *), let token = startToken {
      tell("onPushToStartToken", ["token": token])
    }
    guard first else { return }
    if #available(iOS 17.2, *) {
      Task {
        for await token in OneActivity.pushToStartTokenUpdates {
          self.tell("onPushToStartToken", ["token": Self.hex(token)])
        }
      }
    }
    Task {
      for await activity in OneActivity.activityUpdates {
        await self.endTwins(of: activity)
        self.follow(activity)
      }
    }
  }

  /// The server and the app may each start the same work's activity at the same moment: only one stays.
  private func endTwins(of activity: OneActivity) async {
    let key = Self.key(of: activity.attributes)
    for twin in shown where twin.id != activity.id && Self.key(of: twin.attributes) == key {
      leave(twin)
      await twin.end(nil, dismissalPolicy: .immediate)
    }
  }

  private func follow(_ activity: OneActivity) {
    lock.lock()
    let new = followed.insert(activity.id).inserted
    lock.unlock()
    guard new else { return }
    let key = Self.key(of: activity.attributes)
    Task {
      for await token in activity.pushTokenUpdates {
        self.tell("onPushToken", ["key": key, "token": Self.hex(token)])
      }
    }
    Task {
      for await state in activity.activityStateUpdates {
        guard state == .dismissed else { continue }
        // One whose work is over goes off the Lock Screen by itself: only one swiped away while its work goes on counts.
        if activity.content.state.status != "done", !self.left(activity) {
          self.tell("onDismissed", ["key": key])
        }
        break
      }
    }
  }

  private func leave(_ activity: OneActivity) {
    lock.lock()
    leaving.insert(activity.id)
    lock.unlock()
  }

  private func left(_ activity: OneActivity) -> Bool {
    lock.lock()
    defer { lock.unlock() }
    return leaving.contains(activity.id)
  }

  private func tell(_ event: String, _ body: [String: Any]) {
    lock.lock()
    let emit = self.emit
    lock.unlock()
    emit?(event, body)
  }

  // MARK: Reading

  /// The activities that can still change.
  private var shown: [OneActivity] {
    OneActivity.activities.filter { $0.activityState == .active || $0.activityState == .stale }
  }

  private func activity(_ key: String) -> OneActivity? {
    shown.first { Self.key(of: $0.attributes) == key }
  }

  private static func key(of attributes: OpenSecondActivityAttributes) -> String {
    if let task = attributes.taskId { return "task-\(task)" }
    return "room-\(attributes.roomId)"
  }

  private static func content(_ state: State) -> ActivityContent<State> {
    let relevance: Double
    switch state.status {
    case "waiting": relevance = 100
    case "blocked": relevance = 75
    case "working": relevance = 50
    default: relevance = 25
    }
    return ActivityContent(state: state, staleDate: Date().addingTimeInterval(staleAfter), relevanceScore: relevance)
  }

  private static func read<T: Decodable>(_ type: T.Type, _ json: String) throws -> T {
    try JSONDecoder().decode(type, from: Data(json.utf8))
  }

  private static func hex(_ token: Data) -> String {
    token.map { String(format: "%02x", $0) }.joined()
  }
}
#endif
