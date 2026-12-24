import { concatBytes, constantTimeEqual, utf8Encode } from "../bytes";

/** Four-byte magic prefix of every sealed session preamble: `embh`. */
export const PREAMBLE_MAGIC = utf8Encode("embh");

/** Version 1: `Noise_XX_25519_ChaChaPoly_SHA256`. */
export const SEALED_VERSION_XX = 1;
/** Version 2: `Noise_IK_25519_ChaChaPoly_SHA256` with 0-RTT early data. */
export const SEALED_VERSION_IK = 2;

/** Sealed protocol versions this build speaks, ascending. */
export const SEALED_SPEAKS: readonly number[] = [SEALED_VERSION_XX, SEALED_VERSION_IK];

export type MachinePreamble = { kind: "speaks"; version: number } | { kind: "refused"; versions: number[] };

/** Encodes a 5-byte device preamble offering `version`. */
export function encodeDevicePreamble(version: number): Uint8Array {
  return new Uint8Array([PREAMBLE_MAGIC[0]!, PREAMBLE_MAGIC[1]!, PREAMBLE_MAGIC[2]!, PREAMBLE_MAGIC[3]!, version & 0xff]);
}

/** Encodes a machine version refusal listing supported versions (max 255). */
export function encodeRefusal(speaks: readonly number[]): Uint8Array {
  const list = speaks.slice(0, 255);
  return concatBytes(PREAMBLE_MAGIC, new Uint8Array([0, list.length, ...list]));
}

/** Selects the highest version spoken by both device and machine above `floor`, or `null`. */
export function offerSealedVersion(speaks: readonly number[], listed?: readonly number[] | null, floor?: number | null): number | null {
  let best: number | null = null;
  for (const version of speaks) {
    if (listed != null && !listed.includes(version)) continue;
    if (floor != null && version < floor) continue;
    if (best === null || version > best) best = version;
  }
  return best;
}

/** Selects the highest mutually supported version, excluding `Noise_IK` unless `allowIk` is true. */
export function offerSealedVersionForMode(
  speaks: readonly number[],
  listed: readonly number[] | null | undefined,
  floor: number | null | undefined,
  allowIk: boolean,
): number | null {
  if (allowIk) return offerSealedVersion(speaks, listed, floor);
  return offerSealedVersion(
    speaks.filter((v) => v !== SEALED_VERSION_IK),
    listed,
    floor,
  );
}

/** Selects a retry version after a machine refusal without going below `floor`. */
export function afterRefusal(speaks: readonly number[], machineSpeaks: readonly number[], floor?: number | null): number | null {
  return offerSealedVersion(speaks, machineSpeaks, floor);
}

/** Decodes a 5-byte device preamble if complete, returning `"incomplete"`, `"invalid"`, or `{ ok: true, version, consumed: 5 }`. */
export function tryDecodeDevicePreamble(
  bytes: Uint8Array,
): { status: "incomplete" } | { status: "invalid" } | { status: "ok"; version: number; consumed: 5 } {
  if (bytes.length < 5) return { status: "incomplete" };
  if (!constantTimeEqual(bytes.subarray(0, 4), PREAMBLE_MAGIC)) return { status: "invalid" };
  const version = bytes[4]!;
  if (version === 0) return { status: "invalid" };
  return { status: "ok", version, consumed: 5 };
}

/** Decodes a machine preamble or refusal from the front of `bytes`. */
export function tryDecodeMachinePreamble(
  bytes: Uint8Array,
  offeredVersion: number,
): { status: "incomplete" } | { status: "invalid" } | { status: "ok"; preamble: MachinePreamble; consumed: number } {
  if (bytes.length < 5) return { status: "incomplete" };
  if (!constantTimeEqual(bytes.subarray(0, 4), PREAMBLE_MAGIC)) return { status: "invalid" };
  const version = bytes[4]!;
  if (version === 0) {
    if (bytes.length < 6) return { status: "incomplete" };
    const count = bytes[5]!;
    if (bytes.length < 6 + count) return { status: "incomplete" };
    return {
      status: "ok",
      preamble: { kind: "refused", versions: Array.from(bytes.subarray(6, 6 + count)) },
      consumed: 6 + count,
    };
  }
  if (version !== offeredVersion) return { status: "invalid" };
  return {
    status: "ok",
    preamble: { kind: "speaks", version },
    consumed: 5,
  };
}
