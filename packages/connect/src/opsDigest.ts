import { sha256 } from "@noble/hashes/sha2.js";
import { bytesToHex, utf8ToBytes } from "@noble/hashes/utils.js";

/** Current digest schema and fixed field-list version for Report to Ops. */
export const OPS_REPORT_DIGEST_VERSION = 1;

/** Maximum Unicode scalar values preserved in the reported message excerpt. */
export const OPS_REPORT_EXCERPT_MAX_CHARS = 2_000;

/** Maximum Unicode scalar values preserved in an optional incident note. */
export const OPS_REPORT_NOTE_MAX_CHARS = 280;

/** Maximum number of preceding context messages included in a report digest. */
export const OPS_REPORT_CONTEXT_MAX_MESSAGES = 3;

/** Maximum Unicode scalar values preserved per preceding context message excerpt. */
export const OPS_REPORT_CONTEXT_EXCERPT_MAX_CHARS = 400;

/** Author class hashed into the digest version tag and fixed field-name list. */
export type OpsDigestAuthorKind = "agent" | "human";

/** Fixed ordered field names hashed for agent-authored messages (names only, never values). */
export const OPS_DIGEST_FIELDS_AGENT: readonly string[] = [
  "source.space",
  "source.room",
  "source.message",
  "source.author",
  "linked.task",
  "linked.parent_room",
  "runtime.model",
  "runtime.driver",
  "runtime.run_id",
  "runtime.session_id",
  "runtime.machine",
  "runtime.trace_steps",
  "telemetry.app_version",
  "telemetry.platform",
  "telemetry.network_state",
  "telemetry.transport",
];

/** Fixed ordered field names hashed for human-authored and system event messages. */
export const OPS_DIGEST_FIELDS_HUMAN: readonly string[] = [
  "source.space",
  "source.room",
  "source.message",
  "source.author",
  "linked.task",
  "linked.parent_room",
  "telemetry.app_version",
  "telemetry.platform",
  "telemetry.network_state",
  "telemetry.transport",
];

/** Preceding same-room context message hashed when `includeContext` is true. */
export interface OpsDigestContextItem {
  id: number;
  text: string;
}

/** Inputs hashed identically by Rust and TypeScript for Report to Ops. */
export interface OpsReportDigestInput {
  listVersion?: number;
  authorKind: OpsDigestAuthorKind;
  messageId: number;
  messageExcerpt: string;
  note?: string | null;
  includeContext: boolean;
  context?: readonly OpsDigestContextItem[];
}

/** Maps a wire `source.authorKind` value (`"assistant"`, `"owner"`, `"event"`) to its digest author class. */
export function opsDigestAuthorKindFromSource(authorKind: string): OpsDigestAuthorKind {
  return authorKind === "assistant" ? "agent" : "human";
}

/** Returns the fixed ordered field-name list hashed for the given author class. */
export function opsDigestFieldsFor(authorKind: OpsDigestAuthorKind): readonly string[] {
  return authorKind === "agent" ? OPS_DIGEST_FIELDS_AGENT : OPS_DIGEST_FIELDS_HUMAN;
}

/** Clips `raw` to at most `maxChars` Unicode scalar values without adding an ellipsis. */
export function clipUnicodeChars(raw: string, maxChars: number): string {
  if (maxChars <= 0) return "";
  const scalars = Array.from(raw);
  if (scalars.length <= maxChars) return raw;
  return scalars.slice(0, maxChars).join("");
}

const OPS_TRIM_START = /^[\s\u0085\uFEFF]+/;
const OPS_TRIM_END = /[\s\u0085\uFEFF]+$/;

/** Trims Unicode White_Space (including U+0085 NEL) and U+FEFF BOM identically to Rust. */
export function trimOpsWhitespace(raw: string): string {
  return raw.replace(OPS_TRIM_START, "").replace(OPS_TRIM_END, "");
}

function trimEndOpsWhitespace(raw: string): string {
  return raw.replace(OPS_TRIM_END, "");
}

/**
 * Canonicalizes text identically to Rust `canonicalize_ops_text`:
 * `trim (Unicode White_Space + U+FEFF) -> UTF-8 NFC normalization -> truncate by Unicode scalar values with "…"`.
 */
export function canonicalizeOpsText(raw: string, maxChars: number): string {
  if (maxChars <= 0) return "";
  const nfc = trimOpsWhitespace(raw).normalize("NFC");
  const scalars = Array.from(nfc);
  if (scalars.length <= maxChars) {
    return nfc;
  }
  const kept = scalars.slice(0, Math.max(0, maxChars - 1)).join("");
  return `${trimEndOpsWhitespace(kept)}…`;
}

function encodeLengthPrefixed(tag: string, valueBytes: Uint8Array): Uint8Array {
  const tagBytes = utf8ToBytes(tag);
  const len = valueBytes.length >>> 0;
  const out = new Uint8Array(tagBytes.length + 1 + 4 + 1 + valueBytes.length + 1);
  let offset = 0;
  out.set(tagBytes, offset);
  offset += tagBytes.length;
  out[offset++] = 0x3a; // ':'
  out[offset++] = (len >>> 24) & 0xff;
  out[offset++] = (len >>> 16) & 0xff;
  out[offset++] = (len >>> 8) & 0xff;
  out[offset++] = len & 0xff;
  out[offset++] = 0x3a; // ':'
  out.set(valueBytes, offset);
  offset += valueBytes.length;
  out[offset] = 0x0a; // '\n'
  return out;
}

function concatBytes(parts: readonly Uint8Array[]): Uint8Array {
  let total = 0;
  for (const part of parts) {
    total += part.length;
  }
  const out = new Uint8Array(total);
  let offset = 0;
  for (const part of parts) {
    out.set(part, offset);
    offset += part.length;
  }
  return out;
}

/**
 * Computes the deterministic lowercase hex SHA-256 digest shared with Rust `compute_ops_report_digest`.
 *
 * Uses length-prefixed UTF-8 concatenation (never `JSON.stringify`).
 */
export function computeOpsReportDigest(input: OpsReportDigestInput): string {
  const listVersion = input.listVersion ?? OPS_REPORT_DIGEST_VERSION;
  const fields = opsDigestFieldsFor(input.authorKind);
  const ctxSlice = input.includeContext ? (input.context ?? []).slice(0, OPS_REPORT_CONTEXT_MAX_MESSAGES) : [];

  const parts: Uint8Array[] = [
    utf8ToBytes("opensecond.ops_report.digest\n"),
    encodeLengthPrefixed("version", utf8ToBytes(`v${listVersion}:${input.authorKind}`)),
    encodeLengthPrefixed("message_id", utf8ToBytes(String(input.messageId))),
    encodeLengthPrefixed("message_excerpt", utf8ToBytes(canonicalizeOpsText(input.messageExcerpt, OPS_REPORT_EXCERPT_MAX_CHARS))),
    encodeLengthPrefixed("note", utf8ToBytes(input.note != null ? canonicalizeOpsText(input.note, OPS_REPORT_NOTE_MAX_CHARS) : "")),
    encodeLengthPrefixed("fields_count", utf8ToBytes(String(fields.length))),
  ];

  for (const field of fields) {
    parts.push(encodeLengthPrefixed("field", utf8ToBytes(field)));
  }

  parts.push(encodeLengthPrefixed("context_count", utf8ToBytes(String(ctxSlice.length))));
  for (const item of ctxSlice) {
    parts.push(encodeLengthPrefixed("context_id", utf8ToBytes(String(item.id))));
    parts.push(encodeLengthPrefixed("context_excerpt", utf8ToBytes(canonicalizeOpsText(item.text, OPS_REPORT_CONTEXT_EXCERPT_MAX_CHARS))));
  }

  return bytesToHex(sha256(concatBytes(parts)));
}

/**
 * Computes the canonical lowercase hex SHA-256 digest of just the reported message excerpt.
 * Sent alongside `previewDigest` so the server can distinguish `message_changed` from `details_changed`.
 */
export function computeOpsExcerptDigest(excerpt: string): string {
  const canonical = canonicalizeOpsText(excerpt, OPS_REPORT_EXCERPT_MAX_CHARS);
  return bytesToHex(
    sha256(concatBytes([utf8ToBytes("opensecond.ops_report.excerpt\n"), encodeLengthPrefixed("excerpt", utf8ToBytes(canonical))])),
  );
}
