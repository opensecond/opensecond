package ai.opensecond.mobile.nativecrypto

import com.github.luben.zstd.Zstd
import com.github.luben.zstd.ZstdInputStream
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.MessageDigest
import java.security.NoSuchAlgorithmException
import java.security.Signature
import java.security.spec.PKCS8EncodedKeySpec
import java.security.spec.X509EncodedKeySpec
import java.util.zip.GZIPInputStream
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.Mac
import javax.crypto.spec.IvParameterSpec
import javax.crypto.spec.SecretKeySpec

private const val MAX_DECOMPRESSED_BYTES = 64 * 1024 * 1024

// RFC 8410 ASN.1 DER prefixes for 32-byte raw X25519 and Ed25519 keys.
private val X25519_PKCS8_PREFIX = byteArrayOf(
  0x30, 0x2E, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06,
  0x03, 0x2B, 0x65, 0x6E, 0x04, 0x22, 0x04, 0x20,
)
private val X25519_X509_PREFIX = byteArrayOf(
  0x30, 0x2A, 0x30, 0x05, 0x06, 0x03, 0x2B, 0x65,
  0x6E, 0x03, 0x21, 0x00,
)
private val ED25519_PKCS8_PREFIX = byteArrayOf(
  0x30, 0x2E, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06,
  0x03, 0x2B, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
)
private val ED25519_X509_PREFIX = byteArrayOf(
  0x30, 0x2A, 0x30, 0x05, 0x06, 0x03, 0x2B, 0x65,
  0x70, 0x03, 0x21, 0x00,
)

// Ed25519 group order L in little-endian byte order for canonical scalar checks (s < L).
private val ED25519_ORDER_LE = intArrayOf(
  0xED, 0xD3, 0xF5, 0x5C, 0x1A, 0x63, 0x12, 0x58,
  0xD6, 0x9C, 0xF7, 0xA2, 0xDE, 0xF9, 0xDE, 0x14,
  0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
  0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10,
)

private fun concat(a: ByteArray, b: ByteArray): ByteArray {
  val out = ByteArray(a.size + b.size)
  System.arraycopy(a, 0, out, 0, a.size)
  System.arraycopy(b, 0, out, a.size, b.size)
  return out
}

private fun isAllZero(bytes: ByteArray): Boolean {
  var acc = 0
  for (b in bytes) {
    acc = acc or (b.toInt() and 0xFF)
  }
  return acc == 0
}

private fun isCanonicalEd25519Scalar(sig: ByteArray): Boolean {
  if (sig.size != 64) return false
  for (i in 31 downTo 0) {
    val sByte = sig[32 + i].toInt() and 0xFF
    val lByte = ED25519_ORDER_LE[i]
    if (sByte < lByte) return true
    if (sByte > lByte) return false
  }
  return false
}

private fun readBounded(stream: java.io.InputStream): ByteArray {
  val out = ByteArrayOutputStream()
  val buf = ByteArray(16_384)
  var total = 0
  while (true) {
    val read = stream.read(buf)
    if (read <= 0) break
    total += read
    if (total > MAX_DECOMPRESSED_BYTES) {
      throw IllegalStateException("Decompressed payload exceeds safety limit")
    }
    out.write(buf, 0, read)
  }
  return out.toByteArray()
}

private object ZstdBridge {
  private val available: Boolean by lazy {
    try {
      val probe = Zstd.compress(ByteArray(0), 1)
      Zstd.decompress(probe, 0)
      true
    } catch (_: UnsatisfiedLinkError) {
      false
    } catch (_: NoClassDefFoundError) {
      false
    } catch (_: Throwable) {
      false
    }
  }

  private val decompressUsingDict6 by lazy {
    try {
      Zstd::class.java.getMethod(
        "decompressUsingDict",
        ByteArray::class.java,
        Int::class.javaPrimitiveType,
        ByteArray::class.java,
        Int::class.javaPrimitiveType,
        Int::class.javaPrimitiveType,
        ByteArray::class.java,
      )
    } catch (_: Throwable) {
      null
    }
  }

  private val decompressUsingDict3 by lazy {
    try {
      Zstd::class.java.getMethod(
        "decompressUsingDict",
        ByteArray::class.java,
        ByteArray::class.java,
        ByteArray::class.java,
      )
    } catch (_: Throwable) {
      null
    }
  }

  private val decompressWithDict3 by lazy {
    try {
      Zstd::class.java.getMethod(
        "decompress",
        ByteArray::class.java,
        ByteArray::class.java,
        Int::class.javaPrimitiveType,
      )
    } catch (_: Throwable) {
      null
    }
  }

  private val streamSetDict by lazy {
    try {
      ZstdInputStream::class.java.getMethod("setDict", ByteArray::class.java)
    } catch (_: Throwable) {
      null
    }
  }

  private val dictAvailable: Boolean by lazy {
    available && (decompressUsingDict6 != null || decompressUsingDict3 != null || decompressWithDict3 != null)
  }

  fun isSupported(): Boolean = available

  fun isDictSupported(): Boolean = dictAvailable

  fun compress(data: ByteArray, level: Int): ByteArray? {
    if (!available) return null
    return try {
      Zstd.compress(data, level)
    } catch (_: UnsatisfiedLinkError) {
      null
    } catch (_: NoClassDefFoundError) {
      null
    } catch (_: Throwable) {
      null
    }
  }

  fun decompress(data: ByteArray): ByteArray? {
    if (!available) return null
    return try {
      val frameSize = Zstd.getFrameContentSize(data)
      if (frameSize in 0..MAX_DECOMPRESSED_BYTES.toLong()) {
        Zstd.decompress(data, frameSize.toInt())
      } else {
        ZstdInputStream(ByteArrayInputStream(data)).use { readBounded(it) }
      }
    } catch (_: UnsatisfiedLinkError) {
      null
    } catch (_: NoClassDefFoundError) {
      null
    } catch (_: Throwable) {
      null
    }
  }

  fun decompressWithDict(data: ByteArray, dict: ByteArray): ByteArray? {
    if (!dictAvailable || data.isEmpty() || dict.isEmpty()) return null
    return try {
      val frameSize = Zstd.getFrameContentSize(data)
      if (frameSize in 0..MAX_DECOMPRESSED_BYTES.toLong()) {
        val dst = ByteArray(frameSize.toInt())
        val method6 = decompressUsingDict6
        if (method6 != null) {
          val written = (method6.invoke(null, dst, 0, data, 0, data.size, dict) as Number).toLong()
          if (Zstd.isError(written) || written !in 0..MAX_DECOMPRESSED_BYTES.toLong()) return null
          return if (written.toInt() == dst.size) dst else dst.copyOf(written.toInt())
        }
        val method3 = decompressUsingDict3
        if (method3 != null) {
          val written = (method3.invoke(null, dst, data, dict) as Number).toLong()
          if (Zstd.isError(written) || written !in 0..MAX_DECOMPRESSED_BYTES.toLong()) return null
          return if (written.toInt() == dst.size) dst else dst.copyOf(written.toInt())
        }
        val decMethod = decompressWithDict3
        if (decMethod != null) {
          val out = decMethod.invoke(null, data, dict, frameSize.toInt()) as ByteArray
          return if (out.size <= MAX_DECOMPRESSED_BYTES) out else null
        }
        null
      } else if (frameSize < 0 && streamSetDict != null) {
        ZstdInputStream(ByteArrayInputStream(data)).use { stream ->
          streamSetDict?.invoke(stream, dict)
          readBounded(stream)
        }
      } else {
        null
      }
    } catch (_: UnsatisfiedLinkError) {
      null
    } catch (_: NoClassDefFoundError) {
      null
    } catch (_: Throwable) {
      null
    }
  }
}

/** Native Expo module backed by Android JCA/BoringSSL and optional zstd-jni. */
class NativeCryptoModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("OpenSecondNativeCrypto")

    Function("isZstdSupported") {
      ZstdBridge.isSupported()
    }

    Function("isZstdDictSupported") {
      ZstdBridge.isDictSupported()
    }

    Function("x25519KeyPair") {
      try {
        val generator = KeyPairGenerator.getInstance("X25519")
        val pair = generator.generateKeyPair()
        val privEncoded = pair.private.encoded
        val pubEncoded = pair.public.encoded
        if (privEncoded.size < 32 || pubEncoded.size < 32) return@Function null
        val privRaw = privEncoded.copyOfRange(privEncoded.size - 32, privEncoded.size)
        val pubRaw = pubEncoded.copyOfRange(pubEncoded.size - 32, pubEncoded.size)
        concat(privRaw, pubRaw)
      } catch (_: NoSuchAlgorithmException) {
        null
      } catch (_: Throwable) {
        null
      }
    }

    Function("x25519PublicKey") { privateKey: ByteArray ->
      if (privateKey.size != 32) return@Function null
      try {
        val kf = KeyFactory.getInstance("X25519")
        val priv = kf.generatePrivate(PKCS8EncodedKeySpec(concat(X25519_PKCS8_PREFIX, privateKey)))
        val encoded = priv.encoded
        if (encoded.size >= 64) {
          encoded.copyOfRange(encoded.size - 32, encoded.size)
        } else {
          null
        }
      } catch (_: NoSuchAlgorithmException) {
        null
      } catch (_: Throwable) {
        null
      }
    }

    Function("x25519SharedSecret") { privateKey: ByteArray, publicKey: ByteArray ->
      if (privateKey.size != 32 || publicKey.size != 32) return@Function null
      try {
        val kf = KeyFactory.getInstance("X25519")
        val priv = kf.generatePrivate(PKCS8EncodedKeySpec(concat(X25519_PKCS8_PREFIX, privateKey)))
        val pub = kf.generatePublic(X509EncodedKeySpec(concat(X25519_X509_PREFIX, publicKey)))
        val ka = KeyAgreement.getInstance("X25519")
        ka.init(priv)
        ka.doPhase(pub, true)
        val secret = ka.generateSecret()
        if (secret.size != 32 || isAllZero(secret)) null else secret
      } catch (_: NoSuchAlgorithmException) {
        throw UnsupportedOperationException("X25519 unavailable on this platform")
      } catch (_: Throwable) {
        null
      }
    }

    Function("ed25519KeyPair") {
      try {
        val generator = KeyPairGenerator.getInstance("Ed25519")
        val pair = generator.generateKeyPair()
        val privEncoded = pair.private.encoded
        val pubEncoded = pair.public.encoded
        if (privEncoded.size < 32 || pubEncoded.size < 32) return@Function null
        val seedRaw = privEncoded.copyOfRange(privEncoded.size - 32, privEncoded.size)
        val pubRaw = pubEncoded.copyOfRange(pubEncoded.size - 32, pubEncoded.size)
        concat(seedRaw, pubRaw)
      } catch (_: NoSuchAlgorithmException) {
        null
      } catch (_: Throwable) {
        null
      }
    }

    Function("ed25519PublicKey") { seed: ByteArray ->
      if (seed.size != 32) return@Function null
      try {
        val kf = KeyFactory.getInstance("Ed25519")
        val priv = kf.generatePrivate(PKCS8EncodedKeySpec(concat(ED25519_PKCS8_PREFIX, seed)))
        val encoded = priv.encoded
        if (encoded.size >= 64) {
          encoded.copyOfRange(encoded.size - 32, encoded.size)
        } else {
          null
        }
      } catch (_: NoSuchAlgorithmException) {
        null
      } catch (_: Throwable) {
        null
      }
    }

    Function("ed25519Sign") { seed: ByteArray, message: ByteArray ->
      if (seed.size != 32) return@Function null
      try {
        val kf = KeyFactory.getInstance("Ed25519")
        val priv = kf.generatePrivate(PKCS8EncodedKeySpec(concat(ED25519_PKCS8_PREFIX, seed)))
        val signer = Signature.getInstance("Ed25519")
        signer.initSign(priv)
        signer.update(message)
        signer.sign()
      } catch (_: NoSuchAlgorithmException) {
        null
      } catch (_: Throwable) {
        null
      }
    }

    Function("ed25519Verify") { publicKey: ByteArray, message: ByteArray, signature: ByteArray ->
      if (publicKey.size != 32 || signature.size != 64 || !isCanonicalEd25519Scalar(signature)) {
        return@Function false
      }
      val kf = KeyFactory.getInstance("Ed25519")
      val pub = kf.generatePublic(X509EncodedKeySpec(concat(ED25519_X509_PREFIX, publicKey)))
      val verifier = Signature.getInstance("Ed25519")
      verifier.initVerify(pub)
      verifier.update(message)
      verifier.verify(signature)
    }

    Function("chacha20Poly1305Encrypt") { key: ByteArray, nonce: ByteArray, aad: ByteArray, plaintext: ByteArray ->
      require(key.size == 32) { "ChaCha20-Poly1305 key must be 32 bytes" }
      require(nonce.size == 12) { "ChaCha20-Poly1305 nonce must be 12 bytes" }
      val cipher = Cipher.getInstance("ChaCha20-Poly1305")
      cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(key, "ChaCha20"), IvParameterSpec(nonce))
      if (aad.isNotEmpty()) cipher.updateAAD(aad)
      cipher.doFinal(plaintext)
    }

    Function("chacha20Poly1305Decrypt") { key: ByteArray, nonce: ByteArray, aad: ByteArray, ciphertext: ByteArray ->
      require(key.size == 32) { "ChaCha20-Poly1305 key must be 32 bytes" }
      require(nonce.size == 12) { "ChaCha20-Poly1305 nonce must be 12 bytes" }
      require(ciphertext.size >= 16) { "AEAD decryption failed" }
      val cipher = Cipher.getInstance("ChaCha20-Poly1305")
      cipher.init(Cipher.DECRYPT_MODE, SecretKeySpec(key, "ChaCha20"), IvParameterSpec(nonce))
      if (aad.isNotEmpty()) cipher.updateAAD(aad)
      cipher.doFinal(ciphertext)
    }

    Function("sha256") { data: ByteArray ->
      MessageDigest.getInstance("SHA-256").digest(data)
    }

    Function("hmacSha256") { key: ByteArray, data: ByteArray ->
      val mac = Mac.getInstance("HmacSHA256")
      mac.init(SecretKeySpec(key, "HmacSHA256"))
      mac.doFinal(data)
    }

    Function("decompressGzip") { data: ByteArray ->
      GZIPInputStream(ByteArrayInputStream(data)).use { readBounded(it) }
    }

    Function("decompressZstd") { data: ByteArray ->
      ZstdBridge.decompress(data)
    }

    Function("decompressZstdWithDict") { data: ByteArray, dict: ByteArray ->
      ZstdBridge.decompressWithDict(data, dict)
    }

    Function("compressZstd") { data: ByteArray, level: Int ->
      ZstdBridge.compress(data, level)
    }
  }
}
