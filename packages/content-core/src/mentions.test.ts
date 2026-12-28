import { describe, expect, it } from "vitest";
import * as contentCore from "./index";
import {
  FSI,
  NBSP,
  PDI,
  RTL_RE,
  extractActiveMentionQuery,
  filterMentionCandidates,
  findMentionSpans,
  formatMentionToken,
  handleOf,
  isRtlText,
  maskCodeSpans,
  normalizeMentionKey,
  stripMentionMarks,
  wireMentionToken,
  type MentionTagEntry,
} from "./mentions";

const entries: MentionTagEntry[] = [
  { id: "product", name: "Product", handle: "Product" },
  { id: "designer", name: "Product Designer", handle: "Product-Designer" },
  { id: "dr-ada", name: "Dr. Ada", handle: "Dr.-Ada" },
  { id: "main", name: "Your assistant", handle: "main" },
  { id: "dana@example.com", name: "Dana Lee", handle: "Dana-Lee" },
];

describe("mentions", () => {
  it("exports marks and RTL detection helpers from both subpath and barrel", () => {
    expect(NBSP).toBe("\u00A0");
    expect(FSI).toBe("\u2068");
    expect(PDI).toBe("\u2069");
    expect(RTL_RE.test("مرحبا")).toBe(true);
    expect(RTL_RE.test("שלום")).toBe(true);
    expect(RTL_RE.test("hello")).toBe(false);
    expect(isRtlText("hello world")).toBe(false);
    expect(isRtlText("@Product Designer مرحبا")).toBe(true);
    expect(isRtlText("שלום @Theo")).toBe(true);

    expect(contentCore.NBSP).toBe(NBSP);
    expect(contentCore.findMentionSpans).toBe(findMentionSpans);
    expect(contentCore.extractActiveMentionQuery).toBe(extractActiveMentionQuery);
    expect(contentCore.filterMentionCandidates).toBe(filterMentionCandidates);
  });

  it("formats handles and wire mention tokens", () => {
    expect(handleOf("  Product   Designer ")).toBe("Product-Designer");
    expect(wireMentionToken({ id: "designer", name: "Product Designer" })).toBe("@Product-Designer");
    expect(wireMentionToken({ id: "designer", name: "@Product Designer" })).toBe("@Product-Designer");
    expect(wireMentionToken({ id: "dr-ada", name: "Dr. Ada" })).toBe("@Dr. Ada");
    expect(wireMentionToken({ id: "main", name: "Your assistant" })).toBe("@main");
    expect(wireMentionToken({ id: "main", name: "Juniper" })).toBe("@Juniper");
  });

  it("strips mention control marks and normalizes keys", () => {
    const isolated = `${FSI}@Product${NBSP}Designer${PDI}`;
    expect(stripMentionMarks(isolated)).toBe("@Product Designer");
    expect(normalizeMentionKey(isolated)).toBe("product designer");
    expect(normalizeMentionKey("@Product-Designer")).toBe("product designer");
    expect(normalizeMentionKey("  Product   Designer  ")).toBe("product designer");
  });

  it("masks inline, multi-tick, fenced, and unclosed code spans while preserving length", () => {
    expect(maskCodeSpans("plain text")).toBe("plain text");

    const inline = "run `@Product Designer` then @Product";
    const maskedInline = maskCodeSpans(inline);
    expect(maskedInline.length).toBe(inline.length);
    expect(maskedInline).toBe("run ``````````````````` then @Product");

    const multi = "use ``@Dr. Ada `inside` `` then @Product";
    const maskedMulti = maskCodeSpans(multi);
    expect(maskedMulti.length).toBe(multi.length);
    expect(maskedMulti.endsWith("then @Product")).toBe(true);
    expect(maskedMulti).not.toContain("@Dr. Ada");

    const fenced = "hi\n```\n@Product Designer\n```\n@Product";
    const maskedFenced = maskCodeSpans(fenced);
    expect(maskedFenced.length).toBe(fenced.length);
    expect(maskedFenced).not.toContain("@Product Designer");
    expect(maskedFenced.endsWith("@Product")).toBe(true);

    const unclosed = "before `@Product Designer";
    const maskedUnclosed = maskCodeSpans(unclosed);
    expect(maskedUnclosed.length).toBe(unclosed.length);
    expect(maskedUnclosed).toBe("before ``````````````````");
  });

  it("finds mention spans longest-first across spaced, hyphenated, id, and isolated forms", () => {
    expect(findMentionSpans("", entries)).toEqual([]);
    expect(findMentionSpans("@Product", [])).toEqual([]);

    const text = `hi @Product-Designer and ${FSI}@Product${NBSP}Designer${PDI}, @Product, @dr-ada, @Dana-Lee, \`@Product\`, dana@example.com`;
    const spans = findMentionSpans(text, entries);
    expect(spans.map((span) => [span.entry.id, span.raw])).toEqual([
      ["designer", "@Product-Designer"],
      ["designer", `${FSI}@Product${NBSP}Designer${PDI}`],
      ["product", "@Product"],
      ["dr-ada", "@dr-ada"],
      ["dana@example.com", "@Dana-Lee"],
    ]);
    for (const span of spans) {
      expect(text.slice(span.start, span.end)).toBe(span.raw);
    }
  });

  it("formats mention tokens with default and explicit options", () => {
    expect(formatMentionToken("Product Designer")).toBe(`@Product${NBSP}Designer`);
    expect(formatMentionToken("@Product Designer", { keepTogether: false })).toBe("@Product Designer");
    expect(formatMentionToken("Product Designer", { keepTogether: true, rtl: true })).toBe(`${FSI}@Product${NBSP}Designer${PDI}`);
    expect(formatMentionToken("Product Designer", { keepTogether: false, rtl: true })).toBe(`${FSI}@Product Designer${PDI}`);
  });

  it("extracts active mention queries and rejects emails, code spans, and invalid sequences", () => {
    expect(extractActiveMentionQuery("@")).toEqual({ start: 0, end: 1, query: "" });
    expect(extractActiveMentionQuery("hey @des")).toEqual({ start: 4, end: 8, query: "des" });
    expect(extractActiveMentionQuery("hey @des later", 8)).toEqual({ start: 4, end: 8, query: "des" });
    expect(extractActiveMentionQuery("hey @des", 99)).toEqual({ start: 4, end: 8, query: "des" });
    expect(extractActiveMentionQuery("hey @des", -5)).toBeNull();
    expect(extractActiveMentionQuery("mail dana@example.com")).toBeNull();
    expect(extractActiveMentionQuery("run `@des")).toBeNull();
    expect(extractActiveMentionQuery("line\n@")).toEqual({ start: 5, end: 6, query: "" });
    expect(extractActiveMentionQuery("@a\nb")).toBeNull();
    expect(extractActiveMentionQuery("@a  b", undefined, entries)).toBeNull();
    expect(extractActiveMentionQuery("@ leading", undefined, entries)).toBeNull();
    expect(extractActiveMentionQuery(`@${"a".repeat(41)}`)).toBeNull();
    expect(extractActiveMentionQuery("hey @Product Des", undefined, entries)).toEqual({
      start: 4,
      end: 16,
      query: "Product Des",
    });
    expect(extractActiveMentionQuery("hey @Product Des", undefined, ["Product Designer"])).toEqual({
      start: 4,
      end: 16,
      query: "Product Des",
    });
    expect(extractActiveMentionQuery("hey @Product Des")).toBeNull();
    expect(extractActiveMentionQuery("hey @Product Designer ", undefined, entries)).toBeNull();
    expect(extractActiveMentionQuery("hey @unknown word", undefined, entries)).toBeNull();
  });

  it("filters mention candidates by single token, multi-word prefix, and optional limit", () => {
    expect(filterMentionCandidates(entries, "")).toEqual(entries);
    expect(filterMentionCandidates(entries, "", 2).map((c) => c.id)).toEqual(["product", "designer"]);
    expect(filterMentionCandidates(entries, "", 0)).toEqual([]);
    expect(filterMentionCandidates(entries, "prod").map((c) => c.id)).toEqual(["product", "designer"]);
    expect(filterMentionCandidates(entries, "product-d").map((c) => c.id)).toEqual(["designer"]);
    expect(filterMentionCandidates(entries, "dr-ada").map((c) => c.id)).toEqual(["dr-ada"]);
    expect(filterMentionCandidates(entries, "product des").map((c) => c.id)).toEqual(["designer"]);
    expect(filterMentionCandidates(entries, `product${NBSP}des`).map((c) => c.id)).toEqual(["designer"]);
    expect(filterMentionCandidates(entries, "lee").map((c) => c.id)).toEqual(["dana@example.com"]);
    expect(filterMentionCandidates(entries, "nomatch")).toEqual([]);
  });
});
