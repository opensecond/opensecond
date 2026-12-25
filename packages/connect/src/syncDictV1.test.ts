import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { zstdCompressSync, zstdDecompressSync, type ZstdOptions } from "node:zlib";
import { describe, expect, it } from "vitest";
import { utf8Decode, utf8Encode } from "./bytes";
import { SYNC_DICT_V1_BYTES, SYNC_DICT_V1_VERSION, SYNC_ZSTD_DICT_HEADER } from "./syncDictV1";

// @types/node ~22.18 omits the Node 22.23 Zstd `dictionary` option on ZstdOptions.
const withDict = (dictionary: Uint8Array): ZstdOptions => ({ dictionary }) as unknown as ZstdOptions;

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");
const SERVER_DICT_PATH = path.join(REPO_ROOT, "crates/opensecond-server/src/services/sync_dict_v1.zdict");

describe("static Zstd dictionary v1", () => {
  it("matches crates/opensecond-server/src/services/sync_dict_v1.zdict byte-for-byte", () => {
    const serverBytes = new Uint8Array(readFileSync(SERVER_DICT_PATH));
    expect(SYNC_ZSTD_DICT_HEADER).toBe("x-opensecond-zstd-dict");
    expect(SYNC_DICT_V1_VERSION).toBe("v1");
    expect(SYNC_DICT_V1_BYTES.length).toBe(serverBytes.length);
    expect(Buffer.from(SYNC_DICT_V1_BYTES).equals(Buffer.from(serverBytes))).toBe(true);
    const serverHash = createHash("sha256").update(serverBytes).digest("hex");
    const tsHash = createHash("sha256").update(SYNC_DICT_V1_BYTES).digest("hex");
    expect(tsHash).toBe(serverHash);
  });

  it("round-trips a /api/sync envelope using Node zlib with the embedded dictionary", () => {
    const sample = JSON.stringify({
      seq: 42,
      reset: false,
      hasMore: false,
      serverSchemaEpoch: "v1",
      rooms: [{ id: 1, name: "Main", active: true, unread: 0 }],
    });
    const compressed = new Uint8Array(zstdCompressSync(utf8Encode(sample), withDict(SYNC_DICT_V1_BYTES)));
    const decompressed = new Uint8Array(zstdDecompressSync(compressed, withDict(SYNC_DICT_V1_BYTES)));
    expect(utf8Decode(decompressed)).toBe(sample);
    expect(() => zstdDecompressSync(compressed)).toThrow();
  });
});
