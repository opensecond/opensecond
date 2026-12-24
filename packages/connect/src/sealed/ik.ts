import { concatBytes, isValidUnixMillis, MAX_UNIX_MILLIS, readU16be, readU64be, u16be, u64be } from "../bytes";
import { EARLY_DATA_MAX } from "./device";
import { Hello } from "./hello";

export interface IkClientPayload {
  clientTimeMs: number;
  hello: Hello;
  earlyData: Uint8Array;
}

export type IkPayloadErrorKind = "length" | "early_data_too_large" | "timestamp" | "hello";

export class IkPayloadError extends Error {
  readonly kind: IkPayloadErrorKind;

  constructor(kind: IkPayloadErrorKind, message: string) {
    super(message);
    this.name = "IkPayloadError";
    this.kind = kind;
  }
}

/** Encodes `Noise_IK` flight-1 payload matching Rust `IkClientPayload` byte-for-byte. */
export function encodeIkClientPayload(payload: IkClientPayload): Uint8Array {
  if (!isValidUnixMillis(payload.clientTimeMs)) {
    throw new IkPayloadError("timestamp", "Noise_IK client timestamp out of range");
  }
  if (payload.earlyData.length > EARLY_DATA_MAX) {
    throw new IkPayloadError("early_data_too_large", "Noise_IK early data exceeds 8,192 bytes");
  }
  const helloBytes = payload.hello.encode();
  if (helloBytes.length > 0xffff) {
    throw new IkPayloadError("length", "Encoded hello exceeds u16 length");
  }
  return concatBytes(u64be(payload.clientTimeMs), u16be(helloBytes.length), helloBytes, u16be(payload.earlyData.length), payload.earlyData);
}

/** Decodes a canonical `Noise_IK` flight-1 payload, rejecting trailing bytes or oversized early data. */
export function decodeIkClientPayload(bytes: Uint8Array): IkClientPayload {
  if (bytes.length < 12) {
    throw new IkPayloadError("length", "Noise_IK client payload too short");
  }
  const tsBig = readU64be(bytes, 0);
  if (tsBig > BigInt(MAX_UNIX_MILLIS)) {
    throw new IkPayloadError("timestamp", "Noise_IK client timestamp out of range");
  }
  const clientTimeMs = Number(tsBig);
  if (!isValidUnixMillis(clientTimeMs)) {
    throw new IkPayloadError("timestamp", "Noise_IK client timestamp out of range");
  }
  const helloLen = readU16be(bytes, 8);
  const helloEnd = 10 + helloLen;
  if (bytes.length < helloEnd + 2) {
    throw new IkPayloadError("length", "Truncated Noise_IK hello");
  }
  const helloBytes = bytes.subarray(10, helloEnd);
  const earlyLen = readU16be(bytes, helloEnd);
  if (earlyLen > EARLY_DATA_MAX) {
    throw new IkPayloadError("early_data_too_large", "Noise_IK early data exceeds 8,192 bytes");
  }
  const earlyStart = helloEnd + 2;
  if (bytes.length - earlyStart !== earlyLen) {
    throw new IkPayloadError("length", "Noise_IK payload length mismatch");
  }
  const hello = Hello.parse(helloBytes);
  return {
    clientTimeMs,
    hello,
    earlyData: new Uint8Array(bytes.subarray(earlyStart)),
  };
}
