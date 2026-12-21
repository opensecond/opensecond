import { describe, expect, it } from "vitest";
import type { LiveStep } from "@/api";
import { resolveEmberPalette } from "./emberPalette";
import {
  chronicleHeaderLabel,
  groupGlyph,
  groupMeta,
  planHeading,
  planRowMeta,
  resolveActivityGroups,
  stepMark,
  stepSpoken,
  stepsWord,
  summarizePlanDock,
  trailCount,
  visibleTrailSteps,
} from "./liveSteps";
import { hasMarkdownBlockSyntax } from "./streamingLayout";
import { stepDetailSubline } from "./trace";

const step = (status: string, label = "Reading main.rs", kind = "tool"): LiveStep => ({
  id: label,
  kind,
  label,
  status,
});

describe("the working line's trail", () => {
  it("strips legacy thinking steps and counts real steps once one has ended", () => {
    expect(trailCount([])).toBeNull();
    expect(trailCount([step("running")])).toBeNull();
    expect(trailCount([step("done", "Thinking…", "thinking"), step("running")])).toBeNull();
    expect(trailCount([step("done"), step("running")])).toBe(2);
    expect(trailCount([step("failed")])).toBe(1);
    expect(visibleTrailSteps([step("done", "Thinking…", "thinking"), step("done")])).toHaveLength(1);
    expect(stepsWord(1)).toBe("1 step");
    expect(stepsWord(3)).toBe("3 steps");
  });

  it("marks each step, a word it doesn't know as running", () => {
    expect([step("done"), step("failed"), step("running"), step("queued")].map(stepMark)).toEqual(["done", "failed", "running", "running"]);
    expect(stepSpoken(step("failed", "Running: make"))).toBe("Running: make, failed");
    expect(stepDetailSubline({ files: [{ path: "src/app.rs", edited: false }] })).toBe("src/app.rs");
  });

  it("resolves ember tint names to real hex fills and avoids duplicate thinking headings", () => {
    expect(resolveEmberPalette("ember", "#FF5500").core).toMatch(/^#/);
    expect(resolveEmberPalette("amber", "#FF5500").core).toMatch(/^#/);
    expect(resolveEmberPalette("unknown", "#112233").core).toBe("#112233");
    expect(resolveEmberPalette("#ABCDEF").core).toBe("#ABCDEF");

    expect(chronicleHeaderLabel("Thinking…", "Inspecting Spark.tsx")).toBe("Inspecting Spark.tsx");
    expect(chronicleHeaderLabel("Reading Spark.tsx", "Inspecting Spark.tsx")).toBe("Reading Spark.tsx");
    expect(chronicleHeaderLabel(null, null)).toBe("Thinking…");
  });

  it("groups consecutive read steps and summarizes plan dock items", () => {
    const groups = resolveActivityGroups(undefined, [
      step("done", "Thinking…", "thinking"),
      step("done", "Reading a.ts", "tool"),
      step("done", "Reading b.ts", "tool"),
      step("running", "Running: vitest", "tool"),
    ]);
    expect(groups).toHaveLength(2);
    expect(groups[0]?.summary).toBe("Read 2 files");
    expect(groups[1]?.summary).toBe("Running: vitest");

    const dock = summarizePlanDock([
      { id: "1", title: "Fix Spark", status: "done" },
      { id: "2", title: "Test mobile", status: "in_progress", activeLabel: "Testing mobile" },
      { id: "3", title: "Open PR", status: "pending" },
    ]);
    expect(dock).toEqual({
      done: 1,
      total: 3,
      activeLabel: "Testing mobile",
      allDone: false,
    });
  });

  it("detects block markdown markers cheaply", () => {
    expect(hasMarkdownBlockSyntax("Just plain streaming prose")).toBe(false);
    expect(hasMarkdownBlockSyntax("## Heading\nMore")).toBe(true);
    expect(hasMarkdownBlockSyntax("- list item")).toBe(true);
    expect(hasMarkdownBlockSyntax("```ts\nconst x = 1;")).toBe(true);
    expect(hasMarkdownBlockSyntax("$$x^2 + 1$$")).toBe(true);
    expect(hasMarkdownBlockSyntax("\\[x^2 + 1\\]")).toBe(true);
  });
});

describe("the plan card and the tool lines", () => {
  it("heads the plan with how far it is, and words a stopped or skipped step", () => {
    expect(planHeading({ done: 4, total: 5, allDone: false })).toBe("Plan · 4 of 5 steps");
    expect(planHeading({ done: 1, total: 1, allDone: true })).toBe("Plan · all 1 step done");
    expect(planRowMeta({ status: "failed" })).toBe("Stopped");
    expect(planRowMeta({ status: "skipped" })).toBe("Skipped");
    expect(planRowMeta({ status: "done" })).toBeNull();
  });

  it("leads a tool line with the glyph of what it did", () => {
    expect(groupGlyph("edit")).toBe("document-outline");
    expect(groupGlyph("run")).toBe("terminal-outline");
    expect(groupGlyph("search")).toBe("search-outline");
    expect(groupGlyph("something-new")).toBe("construct-outline");
  });

  it("says how a tool line went: running, failed, the lines an edit changed, or how a command ended", () => {
    expect(groupMeta({ status: "running" }, [])).toEqual({ text: "Running…", tone: "faint" });
    expect(groupMeta({ status: "failed" }, [])).toEqual({ text: "Failed", tone: "danger" });
    const edits = [
      { detail: { files: [{ path: "proration.ts", edited: true, added: 60, removed: 10 }] } },
      { detail: { files: [{ path: "plans.ts", edited: true, added: 4, removed: 2 }, { path: "README.md" }] } },
    ];
    expect(groupMeta({ status: "done" }, edits)).toEqual({ text: "+64 \u221212", tone: "faint" });
    expect(groupMeta({ status: "done" }, [{ detail: { command: "npm test", exit: 0 } }])).toEqual({ text: "exit 0", tone: "ok" });
    expect(groupMeta({ status: "done" }, [{ detail: { command: "npm test", exit: 1 } }])).toEqual({ text: "exit 1", tone: "danger" });
    expect(groupMeta({ status: "done" }, [{ detail: null }])).toBeNull();
  });
});
