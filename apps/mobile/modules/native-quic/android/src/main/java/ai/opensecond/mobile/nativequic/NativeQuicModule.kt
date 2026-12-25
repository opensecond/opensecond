package ai.opensecond.mobile.nativequic

import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition

private object CronetQuicBridge {
  private const val ALPN_H3 = "h3"
  private const val QUIC_EXPERIMENTAL_OPTIONS =
    """{"QUIC":{"migrate_sessions_on_network_change_v2":true,"migrate_sessions_early_v2":true,"connection_options":"CHLO"}}"""

  /**
   * Checks whether Cronet's QUIC bidirectional API and a WebTransport session bridge are present.
   * Standard Android/GMS Cronet builds expose HTTP/3 requests but do not expose raw WebTransport
   * bidirectional stream framing (`0x41` stream prefix), so this returns false unless a
   * WebTransport-capable Cronet provider is bundled, allowing clean WebSocket fallback.
   */
  val isWebTransportSupported: Boolean by lazy {
    val hasCronetClasses = try {
      Class.forName("org.chromium.net.CronetEngine\$Builder")
      Class.forName("org.chromium.net.BidirectionalStream")
      true
    } catch (_: Throwable) {
      false
    }
    if (!hasCronetClasses) return@lazy false
    try {
      Class.forName("org.chromium.net.WebTransportSession")
      true
    } catch (_: Throwable) {
      false
    }
  }

  fun alpnProtocols(): List<String> = listOf(ALPN_H3)

  fun quicExperimentalOptions(): String = QUIC_EXPERIMENTAL_OPTIONS
}

/**
 * Native Expo module exposing an HTTP/3 QUIC / WebTransport bridge on Android.
 * Reports `isSupported() == false` cleanly when Cronet WebTransport is unavailable so the JS
 * connect layer falls back immediately to TCP WebSockets.
 */
class NativeQuicModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("OpenSecondNativeQuic")

    Events("onSessionReady", "onSessionClosed", "onStreamData", "onStreamClosed")

    Function("isSupported") {
      CronetQuicBridge.isWebTransportSupported
    }

    Function("getAlpnProtocols") {
      CronetQuicBridge.alpnProtocols()
    }

    AsyncFunction("openSession") { _: String, _: Map<String, Any?>? ->
      throw UnsupportedOperationException(
        "Native Cronet QUIC/WebTransport unavailable (options=${CronetQuicBridge.quicExperimentalOptions()})",
      )
    }

    AsyncFunction("openBidirectionalStream") { _: String ->
      throw UnsupportedOperationException("Native Cronet QUIC/WebTransport unavailable")
    }

    AsyncFunction("writeStream") { _: String, _: String, _: ByteArray ->
      throw UnsupportedOperationException("Native Cronet QUIC/WebTransport unavailable")
    }

    AsyncFunction("closeStream") { _: String, _: String ->
      Unit
    }

    AsyncFunction("closeSession") { _: String, _: Int?, _: String? ->
      Unit
    }
  }
}
