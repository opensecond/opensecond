import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  OPS_REPORT_EXCERPT_MAX_CHARS,
  OPS_REPORT_NOTE_MAX_CHARS,
  canonicalizeOpsText,
  computeOpsExcerptDigest,
  computeOpsReportDigest,
  opsDigestFieldsFor,
  type OpsDigestAuthorKind,
} from "./opsDigest";

interface DigestVector {
  name: string;
  listVersion: number;
  authorKind: OpsDigestAuthorKind;
  messageId: number;
  messageExcerpt: string;
  note: string | null;
  includeContext: boolean;
  context: Array<{ id: number; text: string }>;
  expectedCanonicalExcerpt: string;
  expectedCanonicalNote: string;
  expectedFields: string[];
  expectedExcerptDigest: string;
  expectedDigest: string;
}

interface VectorFile {
  digestVersion: number;
  vectors: DigestVector[];
}

const here = dirname(fileURLToPath(import.meta.url));
const vectorPath = resolve(here, "../../../crates/opensecond-core/test_vectors/ops_report_digest_vectors.json");
const fixture = JSON.parse(readFileSync(vectorPath, "utf8")) as VectorFile;

describe("opsDigest shared cross-language vectors", () => {
  it("matches every committed Rust/TS digest vector exactly", () => {
    expect(fixture.vectors.length).toBeGreaterThan(0);
    for (const v of fixture.vectors) {
      expect(canonicalizeOpsText(v.messageExcerpt, OPS_REPORT_EXCERPT_MAX_CHARS), v.name).toBe(v.expectedCanonicalExcerpt);
      expect(v.note != null ? canonicalizeOpsText(v.note, OPS_REPORT_NOTE_MAX_CHARS) : "", v.name).toBe(v.expectedCanonicalNote);
      expect(opsDigestFieldsFor(v.authorKind), v.name).toEqual(v.expectedFields);
      expect(computeOpsExcerptDigest(v.messageExcerpt), v.name).toBe(v.expectedExcerptDigest);
      expect(
        computeOpsReportDigest({
          listVersion: v.listVersion,
          authorKind: v.authorKind,
          messageId: v.messageId,
          messageExcerpt: v.messageExcerpt,
          note: v.note,
          includeContext: v.includeContext,
          context: v.context,
        }),
        v.name,
      ).toBe(v.expectedDigest);
    }
  });

  it("matches NFD and NFC inputs and differs across authorKind, includeContext, and listVersion", () => {
    const byName = new Map(fixture.vectors.map((v) => [v.name, v]));
    expect(byName.get("nfc_decomposed_combining_mark")?.expectedDigest).toBe(byName.get("nfc_precomposed_matches_nfd")?.expectedDigest);
    expect(byName.get("include_context_false_ignores_context")?.expectedDigest).not.toBe(
      byName.get("include_context_true_caps_at_3_and_400_chars")?.expectedDigest,
    );
    expect(byName.get("include_context_false_ignores_context")?.expectedDigest).not.toBe(
      byName.get("author_kind_human_uses_shorter_field_list")?.expectedDigest,
    );
    expect(byName.get("include_context_false_ignores_context")?.expectedDigest).not.toBe(
      byName.get("version_tag_v2_changes_digest")?.expectedDigest,
    );
    expect(byName.get("redacted_message_and_note_placeholder")?.expectedDigest).not.toBe(
      byName.get("unredacted_placeholder_differs")?.expectedDigest,
    );
  });
});
