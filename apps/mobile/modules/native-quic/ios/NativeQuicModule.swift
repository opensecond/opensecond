import ExpoModulesCore
import Foundation
import Network
import Security

private enum NativeQuicError: Error, LocalizedError {
  case invalidUrl(String)
  case unsupportedScheme
  case sessionNotFound
  case streamNotFound
  case sessionClosed
  case connectTimeout
  case handshakeFailed(String)
  case writeFailed(String)

  var errorDescription: String? {
    switch self {
    case .invalidUrl(let raw):
      return "Invalid WebTransport URL: \(raw)"
    case .unsupportedScheme:
      return "Native QUIC WebTransport requires an https:// URL"
    case .sessionNotFound:
      return "QUIC WebTransport session not found"
    case .streamNotFound:
      return "QUIC WebTransport stream not found"
    case .sessionClosed:
      return "QUIC WebTransport session is closed"
    case .connectTimeout:
      return "QUIC WebTransport handshake timed out"
    case .handshakeFailed(let message):
      return "QUIC WebTransport handshake failed: \(message)"
    case .writeFailed(let message):
      return "QUIC stream write failed: \(message)"
    }
  }
}

private enum H3Constants {
  static let defaultAlpn = "h3"
  static let uniControl: UInt64 = 0x00
  static let frameHeaders: UInt64 = 0x01
  static let frameSettings: UInt64 = 0x04
  static let wtBidiStream: UInt64 = 0x41

  static let settingsQpackMaxTableCapacity: UInt64 = 0x01
  static let settingsQpackBlockedStreams: UInt64 = 0x07
  static let settingsEnableConnectProtocol: UInt64 = 0x08
  static let settingsH3Datagram: UInt64 = 0x33
  static let settingsEnableWebTransport: UInt64 = 0x2b60_3742
  static let settingsWebTransportMaxSessions: UInt64 = 0xc671_706a

  static let maxBidiStreams = 256
  static let maxUniStreams = 64
  static let idleTimeoutMs = 60_000
  static let maxReceiveChunk = 65_536
  static let defaultConnectTimeoutMs = 8_000
  static let maxHeaderBytes = 16_384
}

/// Ensures an async continuation is resumed at most once across racing Network.framework callbacks and timeouts.
private final class OnceResume<T> {
  private let lock = NSLock()
  private var resumed = false
  private let continuation: CheckedContinuation<T, Error>

  init(_ continuation: CheckedContinuation<T, Error>) {
    self.continuation = continuation
  }

  func resume(returning value: T) {
    lock.lock()
    guard !resumed else {
      lock.unlock()
      return
    }
    resumed = true
    lock.unlock()
    continuation.resume(returning: value)
  }

  func resume(throwing error: Error) {
    lock.lock()
    guard !resumed else {
      lock.unlock()
      return
    }
    resumed = true
    lock.unlock()
    continuation.resume(throwing: error)
  }
}

/// Encodes an unsigned 62-bit QUIC variable-length integer (RFC 9000 Section 16).
private func encodeVarint(_ value: UInt64) -> Data {
  if value < (1 << 6) {
    return Data([UInt8(value)])
  } else if value < (1 << 14) {
    let encoded = UInt16(value) | 0x4000
    return Data([UInt8((encoded >> 8) & 0xff), UInt8(encoded & 0xff)])
  } else if value < (1 << 30) {
    let encoded = UInt32(value) | 0x8000_0000
    return Data([
      UInt8((encoded >> 24) & 0xff),
      UInt8((encoded >> 16) & 0xff),
      UInt8((encoded >> 8) & 0xff),
      UInt8(encoded & 0xff),
    ])
  } else {
    let encoded = (value & 0x3fff_ffff_ffff_ffff) | 0xc000_0000_0000_0000
    return Data((0..<8).reversed().map { UInt8((encoded >> ($0 * 8)) & 0xff) })
  }
}

private func decodeVarint(from data: Data, offset: Int) -> (value: UInt64, bytesRead: Int)? {
  guard offset < data.count else { return nil }
  let first = data[data.startIndex + offset]
  let len = 1 << Int(first >> 6)
  guard offset + len <= data.count else { return nil }
  var value = UInt64(first & 0x3f)
  for idx in 1..<len {
    value = (value << 8) | UInt64(data[data.startIndex + offset + idx])
  }
  return (value, len)
}

private func appendQpackInt(_ value: Int, prefixBits: Int, firstBits: UInt8, into out: inout Data) {
  let maxPrefix = (1 << prefixBits) - 1
  if value < maxPrefix {
    out.append(firstBits | UInt8(value))
    return
  }
  out.append(firstBits | UInt8(maxPrefix))
  var remaining = value - maxPrefix
  while remaining >= 128 {
    out.append(UInt8((remaining & 0x7f) | 0x80))
    remaining >>= 7
  }
  out.append(UInt8(remaining))
}

private func appendQpackLiteral(name: String, value: String, into out: inout Data) {
  let nameBytes = Array(name.utf8)
  let valueBytes = Array(value.utf8)
  appendQpackInt(nameBytes.count, prefixBits: 3, firstBits: 0x20, into: &out)
  out.append(contentsOf: nameBytes)
  appendQpackInt(valueBytes.count, prefixBits: 7, firstBits: 0x00, into: &out)
  out.append(contentsOf: valueBytes)
}

private func appendQpackIndexedName(index: Int, value: String, into out: inout Data) {
  let valueBytes = Array(value.utf8)
  appendQpackInt(index, prefixBits: 4, firstBits: 0x50, into: &out)
  appendQpackInt(valueBytes.count, prefixBits: 7, firstBits: 0x00, into: &out)
  out.append(contentsOf: valueBytes)
}

private func buildClientControlStream() -> Data {
  var settingsBody = Data()
  let settings: [(UInt64, UInt64)] = [
    (H3Constants.settingsQpackMaxTableCapacity, 0),
    (H3Constants.settingsQpackBlockedStreams, 0),
    (H3Constants.settingsEnableConnectProtocol, 1),
    (H3Constants.settingsH3Datagram, 1),
    (H3Constants.settingsEnableWebTransport, 1),
    (H3Constants.settingsWebTransportMaxSessions, 64),
  ]
  for (id, value) in settings {
    settingsBody.append(encodeVarint(id))
    settingsBody.append(encodeVarint(value))
  }
  var out = Data()
  out.append(encodeVarint(H3Constants.uniControl))
  out.append(encodeVarint(H3Constants.frameSettings))
  out.append(encodeVarint(UInt64(settingsBody.count)))
  out.append(settingsBody)
  return out
}

private func buildWebTransportConnectFrame(authority: String, path: String) -> Data {
  var headerBlock = Data([0x00, 0x00])  // Required Insert Count = 0, Delta Base = 0
  headerBlock.append(0xc0 | 15)  // Static index 15: :method CONNECT
  appendQpackLiteral(name: ":protocol", value: "webtransport", into: &headerBlock)
  headerBlock.append(0xc0 | 23)  // Static index 23: :scheme https
  appendQpackIndexedName(index: 0, value: authority, into: &headerBlock)
  appendQpackIndexedName(index: 1, value: path, into: &headerBlock)
  var frame = Data()
  frame.append(encodeVarint(H3Constants.frameHeaders))
  frame.append(encodeVarint(UInt64(headerBlock.count)))
  frame.append(headerBlock)
  return frame
}

private func readQpackInt(from data: Data, offset: inout Int, prefixBits: Int) -> Int? {
  guard offset < data.count else { return nil }
  let mask = (1 << prefixBits) - 1
  var value = Int(data[data.startIndex + offset]) & mask
  offset += 1
  if value < mask { return value }
  var shift = 0
  while offset < data.count {
    let byte = Int(data[data.startIndex + offset])
    offset += 1
    value += (byte & 0x7f) << shift
    if (byte & 0x80) == 0 { return value }
    shift += 7
    if shift > 28 { return nil }
  }
  return nil
}

private func readQpackString(from data: Data, offset: inout Int, prefixBits: Int) -> String? {
  guard offset < data.count else { return nil }
  let huffmanBit = 1 << prefixBits
  let isHuffman = (Int(data[data.startIndex + offset]) & huffmanBit) != 0
  guard let length = readQpackInt(from: data, offset: &offset, prefixBits: prefixBits),
        offset + length <= data.count else {
    return nil
  }
  let slice = data[(data.startIndex + offset)..<(data.startIndex + offset + length)]
  offset += length
  if isHuffman {
    return nil
  }
  return String(bytes: slice, encoding: .utf8)
}

/// Checks an HTTP/3 HEADERS response frame for a 200 status matching `crates/opensecond-relay/src/quic.rs`.
private func parseHttp3Status(from buffer: Data) -> (status: Int, complete: Bool)? {
  var offset = 0
  while offset < buffer.count {
    guard let frameType = decodeVarint(from: buffer, offset: offset) else {
      return (0, false)
    }
    offset += frameType.bytesRead
    guard let frameLen = decodeVarint(from: buffer, offset: offset) else {
      return (0, false)
    }
    offset += frameLen.bytesRead
    let payloadLen = Int(frameLen.value)
    guard payloadLen >= 0, offset + payloadLen <= buffer.count else {
      return (0, false)
    }
    let payload = buffer[(buffer.startIndex + offset)..<(buffer.startIndex + offset + payloadLen)]
    offset += payloadLen
    if frameType.value != H3Constants.frameHeaders {
      continue
    }
    var pos = 0
    guard readQpackInt(from: payload, offset: &pos, prefixBits: 8) != nil,
          readQpackInt(from: payload, offset: &pos, prefixBits: 7) != nil else {
      return (0, true)
    }
    while pos < payload.count {
      let lead = payload[payload.startIndex + pos]
      if (lead & 0x80) != 0 {
        guard let index = readQpackInt(from: payload, offset: &pos, prefixBits: 6) else { return (0, true) }
        if index == 25 { return (200, true) }
        if index == 24 { return (103, true) }
        if index == 26 { return (304, true) }
        if index == 27 { return (404, true) }
        if index == 28 { return (503, true) }
      } else if (lead & 0x40) != 0 {
        guard let index = readQpackInt(from: payload, offset: &pos, prefixBits: 4),
              let value = readQpackString(from: payload, offset: &pos, prefixBits: 7) else {
          return (0, true)
        }
        if (24...28).contains(index), let code = Int(value) {
          return (code, true)
        }
      } else if (lead & 0x20) != 0 {
        guard let name = readQpackString(from: payload, offset: &pos, prefixBits: 3),
              let value = readQpackString(from: payload, offset: &pos, prefixBits: 7) else {
          return (0, true)
        }
        if name.lowercased() == ":status", let code = Int(value) {
          return (code, true)
        }
      } else {
        break
      }
    }
    return (0, true)
  }
  return (0, false)
}

private final class QuicSessionState {
  let id: String
  let group: NWConnectionGroup
  let alpn: [String]
  let enableMigration: Bool
  var controlStream: NWConnection?
  var connectStream: NWConnection?
  var incomingStreams: [NWConnection] = []
  var wtSessionId: UInt64 = 0
  var streams: [String: NWConnection] = [:]
  var closed = false

  init(id: String, group: NWConnectionGroup, alpn: [String], enableMigration: Bool) {
    self.id = id
    self.group = group
    self.alpn = alpn
    self.enableMigration = enableMigration
  }
}

/// Native Expo module implementing HTTP/3 QUIC WebTransport sessions with connection migration via Network.framework.
public final class NativeQuicModule: Module {
  private let queue = DispatchQueue(label: "ai.opensecond.nativequic")
  private var sessions: [String: QuicSessionState] = [:]

  public func definition() -> ModuleDefinition {
    Name("OpenSecondNativeQuic")

    Events("onSessionReady", "onSessionClosed", "onStreamData", "onStreamClosed")

    OnDestroy {
      self.queue.async {
        let ids = Array(self.sessions.keys)
        for id in ids {
          self.teardownSession(sessionId: id, closeCode: 1001, reason: "module destroyed")
        }
      }
    }

    Function("isSupported") { () -> Bool in
      if #available(iOS 16.4, *) {
        return true
      }
      return false
    }

    Function("getAlpnProtocols") { () -> [String] in
      [H3Constants.defaultAlpn]
    }

    AsyncFunction("openSession") { (urlString: String, options: [String: Any]?) async throws -> String in
      guard let url = URL(string: urlString),
            let host = url.host,
            !host.isEmpty else {
        throw NativeQuicError.invalidUrl(urlString)
      }
      guard url.scheme?.lowercased() == "https" else {
        throw NativeQuicError.unsupportedScheme
      }

      let portValue = UInt16(url.port ?? 443)
      guard let nwPort = NWEndpoint.Port(rawValue: portValue) else {
        throw NativeQuicError.invalidUrl(urlString)
      }

      let rawAlpn = options?["alpn"] as? [String]
      let alpn = (rawAlpn?.isEmpty == false) ? rawAlpn! : [H3Constants.defaultAlpn]
      let enableMigration = (options?["enableMigration"] as? Bool) ?? true
      let timeoutMs = max(500, min(60_000, (options?["connectTimeoutMs"] as? Int) ?? H3Constants.defaultConnectTimeoutMs))
      let path = url.path.isEmpty ? "/" : url.path
      let authority = url.port == nil ? host : "\(host):\(portValue)"

      return try await withCheckedThrowingContinuation { continuation in
        let once = OnceResume(continuation)
        let sessionId = UUID().uuidString.lowercased()

        let quicOptions = NWProtocolQUIC.Options(alpn: alpn)
        quicOptions.direction = .bidirectional
        quicOptions.initialMaxStreamsBidirectional = H3Constants.maxBidiStreams
        quicOptions.initialMaxStreamsUnidirectional = H3Constants.maxUniStreams
        quicOptions.idleTimeout = H3Constants.idleTimeoutMs
        sec_protocol_options_set_min_tls_protocol_version(quicOptions.securityProtocolOptions, .TLSv13)
        sec_protocol_options_set_tls_server_name(quicOptions.securityProtocolOptions, host)

        let parameters = NWParameters(quic: quicOptions)
        parameters.allowLocalEndpointReuse = true
        if enableMigration {
          parameters.multipathServiceType = .handover
        }

        let descriptor = NWMultiplexGroup(to: .hostPort(host: NWEndpoint.Host(host), port: nwPort))
        let group = NWConnectionGroup(with: descriptor, using: parameters)
        let session = QuicSessionState(id: sessionId, group: group, alpn: alpn, enableMigration: enableMigration)

        self.queue.async {
          self.sessions[sessionId] = session

          let timeoutItem = DispatchWorkItem { [weak self] in
            guard let self else { return }
            self.teardownSession(sessionId: sessionId, closeCode: 1006, reason: "connect timeout")
            once.resume(throwing: NativeQuicError.connectTimeout)
          }
          self.queue.asyncAfter(deadline: .now() + .milliseconds(timeoutMs), execute: timeoutItem)

          group.stateUpdateHandler = { [weak self] state in
            guard let self else { return }
            switch state {
            case .ready:
              if session.connectStream == nil && !session.closed {
                self.startHttp3Session(
                  session: session,
                  authority: authority,
                  path: path,
                  timeoutItem: timeoutItem,
                  once: once
                )
              }
            case .failed(let error):
              timeoutItem.cancel()
              self.teardownSession(sessionId: sessionId, closeCode: 1006, reason: error.localizedDescription)
              once.resume(throwing: NativeQuicError.handshakeFailed(error.localizedDescription))
            case .cancelled:
              timeoutItem.cancel()
              self.teardownSession(sessionId: sessionId, closeCode: 1000, reason: "cancelled")
              once.resume(throwing: NativeQuicError.sessionClosed)
            default:
              break
            }
          }

          group.newConnectionHandler = { [weak self] incoming in
            guard let self, let active = self.sessions[sessionId], !active.closed else {
              incoming.cancel()
              return
            }
            active.incomingStreams.append(incoming)
            incoming.stateUpdateHandler = { [weak self, weak incoming] state in
              guard let self, let incoming else { return }
              switch state {
              case .ready:
                incoming.stateUpdateHandler = nil
                self.drainIncomingStream(sessionId: sessionId, conn: incoming)
              case .failed, .cancelled:
                incoming.stateUpdateHandler = nil
                self.removeIncomingStream(sessionId: sessionId, conn: incoming)
              default:
                break
              }
            }
            incoming.start(queue: self.queue)
          }

          group.start(queue: self.queue)
        }
      }
    }

    AsyncFunction("openBidirectionalStream") { (sessionId: String) async throws -> String in
      try await withCheckedThrowingContinuation { continuation in
        let once = OnceResume(continuation)
        self.queue.async {
          guard let session = self.sessions[sessionId], !session.closed else {
            once.resume(throwing: NativeQuicError.sessionNotFound)
            return
          }
          let streamId = UUID().uuidString.lowercased()
          let streamOptions = NWProtocolQUIC.Options(alpn: session.alpn)
          streamOptions.direction = .bidirectional
          guard let conn = session.group.extract(connectionTo: nil, using: streamOptions) else {
            once.resume(throwing: NativeQuicError.handshakeFailed("failed to extract QUIC bidirectional stream"))
            return
          }
          session.streams[streamId] = conn

          let prefix = encodeVarint(H3Constants.wtBidiStream) + encodeVarint(session.wtSessionId)
          conn.stateUpdateHandler = { [weak self] state in
            guard let self else { return }
            switch state {
            case .ready:
              conn.send(content: prefix, completion: .contentProcessed { error in
                if let error {
                  self.closeStreamInternal(sessionId: sessionId, streamId: streamId, error: error.localizedDescription)
                  once.resume(throwing: NativeQuicError.handshakeFailed(error.localizedDescription))
                  return
                }
                self.receiveStreamLoop(sessionId: sessionId, streamId: streamId, conn: conn)
                once.resume(returning: streamId)
              })
            case .failed(let error):
              self.closeStreamInternal(sessionId: sessionId, streamId: streamId, error: error.localizedDescription)
              once.resume(throwing: NativeQuicError.handshakeFailed(error.localizedDescription))
            case .cancelled:
              self.closeStreamInternal(sessionId: sessionId, streamId: streamId, error: nil)
              once.resume(throwing: NativeQuicError.sessionClosed)
            default:
              break
            }
          }
          conn.start(queue: self.queue)
        }
      }
    }

    AsyncFunction("writeStream") { (sessionId: String, streamId: String, data: Data) async throws in
      try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
        let once = OnceResume(continuation)
        self.queue.async {
          guard let session = self.sessions[sessionId], !session.closed else {
            once.resume(throwing: NativeQuicError.sessionNotFound)
            return
          }
          guard let conn = session.streams[streamId] else {
            once.resume(throwing: NativeQuicError.streamNotFound)
            return
          }
          conn.send(content: data, completion: .contentProcessed { error in
            if let error {
              once.resume(throwing: NativeQuicError.writeFailed(error.localizedDescription))
            } else {
              once.resume(returning: ())
            }
          })
        }
      }
    }

    AsyncFunction("closeStream") { (sessionId: String, streamId: String) async in
      self.queue.async {
        self.closeStreamInternal(sessionId: sessionId, streamId: streamId, error: nil)
      }
    }

    AsyncFunction("closeSession") { (sessionId: String, closeCode: Int?, reason: String?) async in
      self.queue.async {
        self.teardownSession(sessionId: sessionId, closeCode: closeCode ?? 1000, reason: reason ?? "")
      }
    }
  }

  private func startHttp3Session(
    session: QuicSessionState,
    authority: String,
    path: String,
    timeoutItem: DispatchWorkItem,
    once: OnceResume<String>
  ) {
    let ctrlOptions = NWProtocolQUIC.Options(alpn: session.alpn)
    ctrlOptions.direction = .unidirectional
    guard let ctrlConn = session.group.extract(connectionTo: nil, using: ctrlOptions) else {
      timeoutItem.cancel()
      self.teardownSession(sessionId: session.id, closeCode: 1006, reason: "failed to extract HTTP/3 control stream")
      once.resume(throwing: NativeQuicError.handshakeFailed("failed to extract HTTP/3 control stream"))
      return
    }
    session.controlStream = ctrlConn
    ctrlConn.stateUpdateHandler = { state in
      if case .ready = state {
        ctrlConn.send(content: buildClientControlStream(), completion: .contentProcessed { _ in })
      }
    }
    ctrlConn.start(queue: self.queue)

    let connectOptions = NWProtocolQUIC.Options(alpn: session.alpn)
    connectOptions.direction = .bidirectional
    guard let connectConn = session.group.extract(connectionTo: nil, using: connectOptions) else {
      timeoutItem.cancel()
      self.teardownSession(sessionId: session.id, closeCode: 1006, reason: "failed to extract HTTP/3 CONNECT stream")
      once.resume(throwing: NativeQuicError.handshakeFailed("failed to extract HTTP/3 CONNECT stream"))
      return
    }
    session.connectStream = connectConn
    let connectFrame = buildWebTransportConnectFrame(authority: authority, path: path)

    connectConn.stateUpdateHandler = { [weak self] state in
      guard let self else { return }
      switch state {
      case .ready:
        if let meta = connectConn.metadata(definition: NWProtocolQUIC.definition) as? NWProtocolQUIC.Metadata {
          session.wtSessionId = meta.streamIdentifier
        }
        connectConn.send(content: connectFrame, completion: .contentProcessed { error in
          if let error {
            timeoutItem.cancel()
            self.teardownSession(sessionId: session.id, closeCode: 1006, reason: error.localizedDescription)
            once.resume(throwing: NativeQuicError.handshakeFailed(error.localizedDescription))
            return
          }
          self.readConnectResponse(
            session: session,
            conn: connectConn,
            accumulated: Data(),
            timeoutItem: timeoutItem,
            once: once
          )
        })
      case .failed(let error):
        timeoutItem.cancel()
        self.teardownSession(sessionId: session.id, closeCode: 1006, reason: error.localizedDescription)
        once.resume(throwing: NativeQuicError.handshakeFailed(error.localizedDescription))
      case .cancelled:
        timeoutItem.cancel()
        self.teardownSession(sessionId: session.id, closeCode: 1000, reason: "connect cancelled")
        once.resume(throwing: NativeQuicError.sessionClosed)
      default:
        break
      }
    }
    connectConn.start(queue: self.queue)
  }

  private func readConnectResponse(
    session: QuicSessionState,
    conn: NWConnection,
    accumulated: Data,
    timeoutItem: DispatchWorkItem,
    once: OnceResume<String>
  ) {
    conn.receive(minimumIncompleteLength: 1, maximumLength: H3Constants.maxHeaderBytes) { [weak self] data, _, isComplete, error in
      guard let self else { return }
      if session.closed {
        timeoutItem.cancel()
        once.resume(throwing: NativeQuicError.sessionClosed)
        return
      }
      if let error {
        timeoutItem.cancel()
        self.teardownSession(sessionId: session.id, closeCode: 1006, reason: error.localizedDescription)
        once.resume(throwing: NativeQuicError.handshakeFailed(error.localizedDescription))
        return
      }
      var next = accumulated
      if let data, !data.isEmpty {
        next.append(data)
      }
      if next.count > H3Constants.maxHeaderBytes {
        timeoutItem.cancel()
        self.teardownSession(sessionId: session.id, closeCode: 1009, reason: "response headers too large")
        once.resume(throwing: NativeQuicError.handshakeFailed("response headers too large"))
        return
      }
      if let parsed = parseHttp3Status(from: next), parsed.complete {
        timeoutItem.cancel()
        if parsed.status == 200 {
          self.sendEvent("onSessionReady", ["sessionId": session.id])
          self.holdConnectStream(sessionId: session.id, conn: conn)
          once.resume(returning: session.id)
        } else {
          let message = "HTTP/3 WebTransport CONNECT rejected with status \(parsed.status)"
          self.teardownSession(sessionId: session.id, closeCode: 1006, reason: message)
          once.resume(throwing: NativeQuicError.handshakeFailed(message))
        }
        return
      }
      if isComplete {
        timeoutItem.cancel()
        self.teardownSession(sessionId: session.id, closeCode: 1006, reason: "connect stream closed")
        once.resume(throwing: NativeQuicError.handshakeFailed("connect stream closed before response"))
        return
      }
      self.readConnectResponse(session: session, conn: conn, accumulated: next, timeoutItem: timeoutItem, once: once)
    }
  }

  private func holdConnectStream(sessionId: String, conn: NWConnection) {
    conn.receive(minimumIncompleteLength: 1, maximumLength: 256) { [weak self] _, _, isComplete, error in
      guard let self else { return }
      if let error {
        self.teardownSession(sessionId: sessionId, closeCode: 1006, reason: error.localizedDescription)
        return
      }
      if isComplete {
        self.teardownSession(sessionId: sessionId, closeCode: 1000, reason: "remote closed session")
        return
      }
      if let session = self.sessions[sessionId], !session.closed {
        self.holdConnectStream(sessionId: sessionId, conn: conn)
      }
    }
  }

  private func drainIncomingStream(sessionId: String, conn: NWConnection) {
    conn.receive(minimumIncompleteLength: 1, maximumLength: H3Constants.maxReceiveChunk) { [weak self] _, _, isComplete, error in
      guard let self else { return }
      guard let session = self.sessions[sessionId], !session.closed else {
        return
      }
      if error != nil || isComplete {
        self.removeIncomingStream(sessionId: sessionId, conn: conn)
        return
      }
      self.drainIncomingStream(sessionId: sessionId, conn: conn)
    }
  }

  private func removeIncomingStream(sessionId: String, conn: NWConnection) {
    guard let session = sessions[sessionId] else {
      return
    }
    session.incomingStreams.removeAll { $0 === conn }
  }

  private func receiveStreamLoop(sessionId: String, streamId: String, conn: NWConnection) {
    conn.receive(minimumIncompleteLength: 1, maximumLength: H3Constants.maxReceiveChunk) { [weak self] data, _, isComplete, error in
      guard let self else { return }
      guard let session = self.sessions[sessionId], !session.closed, session.streams[streamId] != nil else {
        return
      }
      if let data, !data.isEmpty {
        self.sendEvent(
          "onStreamData",
          [
            "sessionId": sessionId,
            "streamId": streamId,
            "dataBase64": data.base64EncodedString(),
          ]
        )
      }
      if let error {
        self.closeStreamInternal(sessionId: sessionId, streamId: streamId, error: error.localizedDescription)
        return
      }
      if isComplete {
        self.closeStreamInternal(sessionId: sessionId, streamId: streamId, error: nil)
        return
      }
      self.receiveStreamLoop(sessionId: sessionId, streamId: streamId, conn: conn)
    }
  }

  private func closeStreamInternal(sessionId: String, streamId: String, error: String?) {
    guard let session = sessions[sessionId],
          let conn = session.streams.removeValue(forKey: streamId) else {
      return
    }
    conn.cancel()
    var payload: [String: Any] = ["sessionId": sessionId, "streamId": streamId]
    if let error {
      payload["error"] = error
    }
    sendEvent("onStreamClosed", payload)
  }

  private func teardownSession(sessionId: String, closeCode: Int, reason: String) {
    guard let session = sessions.removeValue(forKey: sessionId), !session.closed else {
      return
    }
    session.closed = true
    let openStreams = Array(session.streams.keys)
    for streamId in openStreams {
      if let conn = session.streams.removeValue(forKey: streamId) {
        conn.cancel()
      }
      sendEvent("onStreamClosed", ["sessionId": sessionId, "streamId": streamId])
    }
    for incoming in session.incomingStreams {
      incoming.stateUpdateHandler = nil
      incoming.cancel()
    }
    session.incomingStreams.removeAll()
    session.connectStream?.cancel()
    session.controlStream?.cancel()
    session.group.cancel()
    sendEvent(
      "onSessionClosed",
      [
        "sessionId": sessionId,
        "closeCode": closeCode,
        "reason": reason,
      ]
    )
  }
}
