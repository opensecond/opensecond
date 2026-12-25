import { requireOptionalNativeModule, type NativeModule } from "expo";

// Native QUIC / HTTP/3 WebTransport module (ios/NativeQuicModule.swift, android/.../NativeQuicModule.kt).
// Returns null when running in Expo Go, Web, Node, or a build that does not link the local native module.

export const NATIVE_QUIC_ALPN = "h3" as const;

export interface NativeQuicSessionOptions {
  alpn?: string[];
  enableMigration?: boolean;
  connectTimeoutMs?: number;
}

export type NativeQuicEvents = {
  onSessionReady: (event: { sessionId: string }) => void;
  onSessionClosed: (event: { sessionId: string; closeCode: number; reason: string }) => void;
  onStreamData: (event: { sessionId: string; streamId: string; dataBase64: string }) => void;
  onStreamClosed: (event: { sessionId: string; streamId: string; error?: string }) => void;
};

declare class OpenSecondNativeQuic extends NativeModule<NativeQuicEvents> {
  /** Whether the current native runtime supports HTTP/3 QUIC WebTransport streams. */
  isSupported(): boolean;
  /** Returns the ALPN protocol identifiers advertised by this native transport (`["h3"]`). */
  getAlpnProtocols(): string[];
  /** Opens a QUIC/HTTP/3 WebTransport session to an `https://` relay endpoint and resolves to its session ID. */
  openSession(url: string, options?: NativeQuicSessionOptions): Promise<string>;
  /** Opens an independent WebTransport bidirectional stream on an active session and resolves to its stream ID. */
  openBidirectionalStream(sessionId: string): Promise<string>;
  /** Writes raw bytes onto an open WebTransport bidirectional stream. */
  writeStream(sessionId: string, streamId: string, data: Uint8Array): Promise<void>;
  /** Gracefully closes an open WebTransport bidirectional stream. */
  closeStream(sessionId: string, streamId: string): Promise<void>;
  /** Closes an active QUIC/WebTransport session and all associated streams. */
  closeSession(sessionId: string, closeCode?: number, reason?: string): Promise<void>;
}

export const nativeQuicModule = requireOptionalNativeModule<OpenSecondNativeQuic>("OpenSecondNativeQuic");
