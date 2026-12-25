import Compression
import CryptoKit
import Darwin
import ExpoModulesCore
import Foundation
import zlib

private enum NativeCryptoError: Error, LocalizedError {
  case invalidLength(String)
  case invalidKey(String)
  case decryptFailed
  case decompressFailed(String)
  case outputTooLarge

  var errorDescription: String? {
    switch self {
    case .invalidLength(let message):
      return message
    case .invalidKey(let message):
      return message
    case .decryptFailed:
      return "AEAD decryption failed"
    case .decompressFailed(let message):
      return message
    case .outputTooLarge:
      return "Decompressed payload exceeds safety limit"
    }
  }
}

private let maxDecompressedBytes = 64 * 1024 * 1024

/// Ed25519 group order L in little-endian byte order for canonical scalar checks (`s < L`).
private let ed25519OrderLE: [UInt8] = [
  0xED, 0xD3, 0xF5, 0x5C, 0x1A, 0x63, 0x12, 0x58,
  0xD6, 0x9C, 0xF7, 0xA2, 0xDE, 0xF9, 0xDE, 0x14,
  0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
  0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10,
]

private func isAllZero(_ data: Data) -> Bool {
  var acc: UInt8 = 0
  for byte in data {
    acc |= byte
  }
  return acc == 0
}

private func isCanonicalEd25519Scalar(_ scalar: Data) -> Bool {
  guard scalar.count == 32 else { return false }
  let bytes = Array(scalar)
  for idx in stride(from: 31, through: 0, by: -1) {
    if bytes[idx] < ed25519OrderLE[idx] { return true }
    if bytes[idx] > ed25519OrderLE[idx] { return false }
  }
  return false
}

/// Optional dynamic lookup of libzstd symbols when linked into the host binary.
/// Returns nil cleanly on simulators/builds without libzstd so the JS fallback activates.
private enum ZstdDynamicBridge {
  private typealias CompressFn = @convention(c) (
    UnsafeMutableRawPointer?,
    Int,
    UnsafeRawPointer?,
    Int,
    Int32
  ) -> Int
  private typealias DecompressFn = @convention(c) (
    UnsafeMutableRawPointer?,
    Int,
    UnsafeRawPointer?,
    Int
  ) -> Int
  private typealias CreateDCtxFn = @convention(c) () -> UnsafeMutableRawPointer?
  private typealias FreeDCtxFn = @convention(c) (UnsafeMutableRawPointer?) -> Int
  private typealias DecompressUsingDictFn = @convention(c) (
    UnsafeMutableRawPointer?,
    UnsafeMutableRawPointer?,
    Int,
    UnsafeRawPointer?,
    Int,
    UnsafeRawPointer?,
    Int
  ) -> Int
  private typealias CompressBoundFn = @convention(c) (Int) -> Int
  private typealias GetFrameContentSizeFn = @convention(c) (UnsafeRawPointer?, Int) -> UInt64
  private typealias IsErrorFn = @convention(c) (Int) -> UInt32

  private static let contentSizeUnknown = UInt64.max
  private static let contentSizeError = UInt64.max - 1

  private static let compressPtr: CompressFn? = resolve("ZSTD_compress")
  private static let decompressPtr: DecompressFn? = resolve("ZSTD_decompress")
  private static let createDCtxPtr: CreateDCtxFn? = resolve("ZSTD_createDCtx")
  private static let freeDCtxPtr: FreeDCtxFn? = resolve("ZSTD_freeDCtx")
  private static let decompressUsingDictPtr: DecompressUsingDictFn? = resolve("ZSTD_decompress_usingDict")
  private static let compressBoundPtr: CompressBoundFn? = resolve("ZSTD_compressBound")
  private static let frameSizePtr: GetFrameContentSizeFn? = resolve("ZSTD_getFrameContentSize")
  private static let isErrorPtr: IsErrorFn? = resolve("ZSTD_isError")

  private static func resolve<T>(_ symbol: String) -> T? {
    guard let raw = dlsym(UnsafeMutableRawPointer(bitPattern: -2), symbol) else {
      return nil
    }
    return unsafeBitCast(raw, to: T.self)
  }

  static var isAvailable: Bool {
    compressPtr != nil && decompressPtr != nil && compressBoundPtr != nil && frameSizePtr != nil && isErrorPtr != nil
  }

  static var isDictAvailable: Bool {
    createDCtxPtr != nil && freeDCtxPtr != nil && decompressUsingDictPtr != nil && frameSizePtr != nil && isErrorPtr != nil
  }

  static func compress(_ input: Data, level: Int32) -> Data? {
    guard let compressFn = compressPtr,
          let boundFn = compressBoundPtr,
          let isErr = isErrorPtr else {
      return nil
    }
    let capacity = boundFn(input.count)
    var output = Data(count: capacity)
    let written = output.withUnsafeMutableBytes { outBuf in
      input.withUnsafeBytes { inBuf in
        compressFn(outBuf.baseAddress, capacity, inBuf.baseAddress, input.count, level)
      }
    }
    if isErr(written) != 0 {
      return nil
    }
    output.count = written
    return output
  }

  static func decompress(_ input: Data) -> Data? {
    guard let decompressFn = decompressPtr,
          let sizeFn = frameSizePtr,
          let isErr = isErrorPtr else {
      return nil
    }
    let expected = input.withUnsafeBytes { inBuf in
      sizeFn(inBuf.baseAddress, input.count)
    }
    if expected == contentSizeUnknown || expected == contentSizeError || expected > UInt64(maxDecompressedBytes) {
      return nil
    }
    let capacity = Int(expected)
    var output = Data(count: capacity)
    let written = output.withUnsafeMutableBytes { outBuf in
      input.withUnsafeBytes { inBuf in
        decompressFn(outBuf.baseAddress, capacity, inBuf.baseAddress, input.count)
      }
    }
    if isErr(written) != 0 {
      return nil
    }
    output.count = written
    return output
  }

  static func decompress(_ input: Data, dict: Data) -> Data? {
    guard !input.isEmpty,
          !dict.isEmpty,
          let createDCtxFn = createDCtxPtr,
          let freeDCtxFn = freeDCtxPtr,
          let decompressDictFn = decompressUsingDictPtr,
          let sizeFn = frameSizePtr,
          let isErr = isErrorPtr else {
      return nil
    }
    let expected = input.withUnsafeBytes { inBuf in
      sizeFn(inBuf.baseAddress, input.count)
    }
    if expected == contentSizeUnknown || expected == contentSizeError || expected > UInt64(maxDecompressedBytes) {
      return nil
    }
    guard let dctx = createDCtxFn() else {
      return nil
    }
    defer { _ = freeDCtxFn(dctx) }
    let capacity = Int(expected)
    var output = Data(count: capacity)
    let written = output.withUnsafeMutableBytes { outBuf in
      input.withUnsafeBytes { inBuf in
        dict.withUnsafeBytes { dictBuf in
          decompressDictFn(
            dctx,
            outBuf.baseAddress,
            capacity,
            inBuf.baseAddress,
            input.count,
            dictBuf.baseAddress,
            dict.count
          )
        }
      }
    }
    if isErr(written) != 0 || written > maxDecompressedBytes {
      return nil
    }
    output.count = written
    return output
  }
}

private func inflateGzip(_ input: Data) throws -> Data {
  if input.isEmpty {
    throw NativeCryptoError.decompressFailed("Invalid empty gzip payload")
  }
  var stream = z_stream()
  let initStatus = inflateInit2_(&stream, 16 + MAX_WBITS, ZLIB_VERSION, Int32(MemoryLayout<z_stream>.size))
  guard initStatus == Z_OK else {
    throw NativeCryptoError.decompressFailed("Failed to initialize gzip decoder")
  }
  defer { inflateEnd(&stream) }

  let chunkSize = 16_384
  var output = Data()
  var buffer = [UInt8](repeating: 0, count: chunkSize)

  try input.withUnsafeBytes { rawIn in
    guard let baseAddress = rawIn.bindMemory(to: Bytef.self).baseAddress else {
      throw NativeCryptoError.decompressFailed("Invalid gzip buffer")
    }
    stream.next_in = UnsafeMutablePointer<Bytef>(mutating: baseAddress)
    stream.avail_in = uInt(rawIn.count)

    while true {
      let status: Int32 = buffer.withUnsafeMutableBytes { rawOut in
        let outPtr = rawOut.bindMemory(to: Bytef.self).baseAddress!
        stream.next_out = outPtr
        stream.avail_out = uInt(chunkSize)
        return inflate(&stream, Z_NO_FLUSH)
      }
      let produced = chunkSize - Int(stream.avail_out)
      if produced > 0 {
        if output.count + produced > maxDecompressedBytes {
          throw NativeCryptoError.outputTooLarge
        }
        output.append(contentsOf: buffer[0..<produced])
      }
      if status == Z_STREAM_END {
        break
      }
      if status != Z_OK {
        throw NativeCryptoError.decompressFailed("Corrupt gzip payload")
      }
    }
  }
  return output
}

/// Native Expo module providing CryptoKit, zlib gzip, and optional libzstd primitives.
public final class NativeCryptoModule: Module {
  public func definition() -> ModuleDefinition {
    Name("OpenSecondNativeCrypto")

    Function("isZstdSupported") { () -> Bool in
      ZstdDynamicBridge.isAvailable
    }

    Function("isZstdDictSupported") { () -> Bool in
      ZstdDynamicBridge.isDictAvailable
    }

    Function("x25519KeyPair") { () -> Data in
      let priv = Curve25519.KeyAgreement.PrivateKey()
      var out = Data(capacity: 64)
      out.append(priv.rawRepresentation)
      out.append(priv.publicKey.rawRepresentation)
      return out
    }

    Function("x25519PublicKey") { (privateKey: Data) throws -> Data in
      guard privateKey.count == 32 else {
        throw NativeCryptoError.invalidLength("X25519 private key must be 32 bytes")
      }
      let priv = try Curve25519.KeyAgreement.PrivateKey(rawRepresentation: privateKey)
      return priv.publicKey.rawRepresentation
    }

    Function("x25519SharedSecret") { (privateKey: Data, publicKey: Data) -> Data? in
      guard privateKey.count == 32, publicKey.count == 32 else {
        return nil
      }
      guard let priv = try? Curve25519.KeyAgreement.PrivateKey(rawRepresentation: privateKey),
            let pub = try? Curve25519.KeyAgreement.PublicKey(rawRepresentation: publicKey),
            let shared = try? priv.sharedSecretFromKeyAgreement(with: pub) else {
        return nil
      }
      let raw = shared.withUnsafeBytes { Data($0) }
      if raw.count != 32 || isAllZero(raw) {
        return nil
      }
      return raw
    }

    Function("ed25519KeyPair") { () -> Data in
      let priv = Curve25519.Signing.PrivateKey()
      var out = Data(capacity: 64)
      out.append(priv.rawRepresentation)
      out.append(priv.publicKey.rawRepresentation)
      return out
    }

    Function("ed25519PublicKey") { (seed: Data) throws -> Data in
      guard seed.count == 32 else {
        throw NativeCryptoError.invalidLength("Ed25519 seed must be 32 bytes")
      }
      let priv = try Curve25519.Signing.PrivateKey(rawRepresentation: seed)
      return priv.publicKey.rawRepresentation
    }

    Function("ed25519Sign") { (seed: Data, message: Data) throws -> Data in
      guard seed.count == 32 else {
        throw NativeCryptoError.invalidLength("Ed25519 seed must be 32 bytes")
      }
      let priv = try Curve25519.Signing.PrivateKey(rawRepresentation: seed)
      return try priv.signature(for: message)
    }

    Function("ed25519Verify") { (publicKey: Data, message: Data, signature: Data) -> Bool in
      guard publicKey.count == 32, signature.count == 64 else {
        return false
      }
      guard isCanonicalEd25519Scalar(signature.subarray(from: 32, count: 32)) else {
        return false
      }
      guard let pub = try? Curve25519.Signing.PublicKey(rawRepresentation: publicKey) else {
        return false
      }
      return pub.isValidSignature(signature, for: message)
    }

    Function("chacha20Poly1305Encrypt") { (key: Data, nonce: Data, aad: Data, plaintext: Data) throws -> Data in
      guard key.count == 32 else {
        throw NativeCryptoError.invalidLength("ChaCha20-Poly1305 key must be 32 bytes")
      }
      guard nonce.count == 12 else {
        throw NativeCryptoError.invalidLength("ChaCha20-Poly1305 nonce must be 12 bytes")
      }
      let symKey = SymmetricKey(data: key)
      let chachaNonce = try ChaChaPoly.Nonce(data: nonce)
      let sealed = try ChaChaPoly.seal(plaintext, using: symKey, nonce: chachaNonce, authenticating: aad)
      var out = Data(capacity: sealed.ciphertext.count + sealed.tag.count)
      out.append(sealed.ciphertext)
      out.append(sealed.tag)
      return out
    }

    Function("chacha20Poly1305Decrypt") { (key: Data, nonce: Data, aad: Data, ciphertext: Data) throws -> Data in
      guard key.count == 32 else {
        throw NativeCryptoError.invalidLength("ChaCha20-Poly1305 key must be 32 bytes")
      }
      guard nonce.count == 12 else {
        throw NativeCryptoError.invalidLength("ChaCha20-Poly1305 nonce must be 12 bytes")
      }
      guard ciphertext.count >= 16 else {
        throw NativeCryptoError.decryptFailed
      }
      let symKey = SymmetricKey(data: key)
      let chachaNonce = try ChaChaPoly.Nonce(data: nonce)
      let tagOffset = ciphertext.count - 16
      let body = ciphertext.subarray(from: 0, count: tagOffset)
      let tag = ciphertext.subarray(from: tagOffset, count: 16)
      do {
        let box = try ChaChaPoly.SealedBox(nonce: chachaNonce, ciphertext: body, tag: tag)
        return try ChaChaPoly.open(box, using: symKey, authenticating: aad)
      } catch {
        throw NativeCryptoError.decryptFailed
      }
    }

    Function("sha256") { (data: Data) -> Data in
      Data(SHA256.hash(data: data))
    }

    Function("hmacSha256") { (key: Data, data: Data) -> Data in
      let mac = HMAC<SHA256>.authenticationCode(for: data, using: SymmetricKey(data: key))
      return Data(mac)
    }

    Function("decompressGzip") { (data: Data) throws -> Data in
      try inflateGzip(data)
    }

    Function("decompressZstd") { (data: Data) -> Data? in
      ZstdDynamicBridge.decompress(data)
    }

    Function("decompressZstdWithDict") { (data: Data, dict: Data) -> Data? in
      ZstdDynamicBridge.decompress(data, dict: dict)
    }

    Function("compressZstd") { (data: Data, level: Int) -> Data? in
      ZstdDynamicBridge.compress(data, level: Int32(clamping: level))
    }
  }
}

private extension Data {
  func subarray(from offset: Int, count: Int) -> Data {
    let start = index(startIndex, offsetBy: offset)
    let end = index(start, offsetBy: count)
    return Data(self[start..<end])
  }
}
