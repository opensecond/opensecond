import { describe, expect, it } from "vitest";
import * as clientSync from "./index";
import {
  filterCompactMentions,
  formatMemoryAttributionLine,
  HATCH_SUGGESTION_CHIPS,
  parseActionPromptBlock,
  parseBotHatchedBlock,
  parseMemoryAttributions,
  parseSpawnedThreadBlock,
  type CompactMentionCandidate,
} from "./mentionsAndActions";

describe("mentionsAndActions", () => {
  it("re-exports constants and helpers from the package barrel", () => {
    expect(clientSync.HATCH_SUGGESTION_CHIPS).toBe(HATCH_SUGGESTION_CHIPS);
    expect(clientSync.formatMemoryAttributionLine).toBe(formatMemoryAttributionLine);
    expect(clientSync.filterCompactMentions).toBe(filterCompactMentions);
    expect(clientSync.parseActionPromptBlock).toBe(parseActionPromptBlock);
    expect(clientSync.parseSpawnedThreadBlock).toBe(parseSpawnedThreadBlock);
    expect(clientSync.parseBotHatchedBlock).toBe(parseBotHatchedBlock);
    expect(clientSync.parseMemoryAttributions).toBe(parseMemoryAttributions);
  });

  it("exposes starter hatch suggestion chips", () => {
    expect(HATCH_SUGGESTION_CHIPS).toEqual([
      "Watch my Stripe account and alert me on churn",
      "Review open PRs every morning and flag risks",
      "Summarize urgent inbox threads and calendar conflicts",
    ]);
  });

  describe("formatMemoryAttributionLine", () => {
    it("returns null for null, undefined, empty, or blank-only lists", () => {
      expect(formatMemoryAttributionLine(null)).toBeNull();
      expect(formatMemoryAttributionLine(undefined)).toBeNull();
      expect(formatMemoryAttributionLine([])).toBeNull();
      expect(formatMemoryAttributionLine([{ label: "   " }, { label: "" }])).toBeNull();
    });

    it("formats a single trimmed label without a suffix", () => {
      expect(formatMemoryAttributionLine([{ label: "  Q4 planning  ", roomId: 12 }])).toBe("Remembered from Q4 planning");
    });

    it("ignores blank entries and appends +N for multiple valid labels", () => {
      expect(
        formatMemoryAttributionLine([
          { label: "   " },
          { label: "Design sync", roomId: 4 },
          { label: "" },
          { label: "Ops review", memoryId: "mem-2" },
          { label: "Billing thread", snippet: "annual renewal" },
        ]),
      ).toBe("Remembered from Design sync +2");
    });
  });

  describe("filterCompactMentions", () => {
    it("preserves all 65 matching bots with no artificial 6-item cap", () => {
      const candidates: CompactMentionCandidate[] = Array.from({ length: 65 }, (_, idx) => {
        const num = String(idx + 1).padStart(2, "0");
        return {
          id: `bot-${num}`,
          name: `Agent ${num}`,
          handle: `@agent_${num}`,
          role: "Specialist",
        };
      });

      const all = filterCompactMentions(candidates, "");
      expect(all.items).toHaveLength(65);
      expect(all.totalCount).toBe(65);
      expect(all.showNewBotFooter).toBe(true);
      expect(all.items[0]?.id).toBe("bot-01");
      expect(all.items[64]?.id).toBe("bot-65");

      const filtered = filterCompactMentions(candidates, "agent");
      expect(filtered.items).toHaveLength(65);
      expect(filtered.totalCount).toBe(65);
      expect(filtered.showNewBotFooter).toBe(true);
    });

    it("matches case-insensitively across name, id, and handle (with optional leading @)", () => {
      const candidates: CompactMentionCandidate[] = [
        { id: "ops-sentinel", name: "Watcher", handle: "@ops-watch" },
        { id: "billing-1", name: "Stripe Guard", handle: "revenue" },
        { id: "reviewer", name: "PR Critic", handle: "@pr-critic" },
      ];

      expect(filterCompactMentions(candidates, "OPS-SENTINEL").items.map((c) => c.id)).toEqual(["ops-sentinel"]);
      expect(filterCompactMentions(candidates, "@REV").items.map((c) => c.id)).toEqual(["billing-1", "reviewer"]);
      expect(filterCompactMentions(candidates, "@reven").items.map((c) => c.id)).toEqual(["billing-1"]);
      expect(filterCompactMentions(candidates, "critic").items.map((c) => c.id)).toEqual(["reviewer"]);
      expect(filterCompactMentions(candidates, "nomatch")).toEqual({
        items: [],
        totalCount: 0,
        showNewBotFooter: true,
      });
    });

    it("ranks exact prefix matches on name or handle before substring matches, then alphabetically", () => {
      const candidates: CompactMentionCandidate[] = [
        { id: "c", name: "My Data Bot", handle: "@helper-data" },
        { id: "b", name: "Database Sync", handle: "@db-sync" },
        { id: "a", name: "Zebra", handle: "@data-zebra" },
        { id: "d", name: "Analytics", handle: "@analytics" },
        { id: "e", name: "Alpha Data", handle: "@alpha-data" },
      ];

      const result = filterCompactMentions(candidates, "data");
      expect(result.items.map((c) => c.id)).toEqual(["b", "a", "e", "c"]);
      expect(result.totalCount).toBe(4);
    });

    it("pins @OpenSecond handback (isMain or id === 'main') first when a specialist speaker is sticky", () => {
      const candidates: CompactMentionCandidate[] = [
        { id: "alpha", name: "Alpha", handle: "@alpha" },
        { id: "stripe-bot", name: "Stripe Watcher", handle: "@stripe" },
        { id: "main", name: "OpenSecond", handle: "@opensecond" },
        { id: "beta", name: "Beta", handle: "@beta" },
      ];

      const sticky = filterCompactMentions(candidates, "", { activeSpeakerAgentId: "stripe-bot" });
      expect(sticky.items.map((c) => c.id)).toEqual(["main", "alpha", "beta", "stripe-bot"]);

      const stickyQuery = filterCompactMentions(candidates, "open", { activeSpeakerAgentId: "stripe-bot" });
      expect(stickyQuery.items.map((c) => c.id)).toEqual(["main"]);

      const stickyMiss = filterCompactMentions(candidates, "beta", { activeSpeakerAgentId: "stripe-bot" });
      expect(stickyMiss.items.map((c) => c.id)).toEqual(["beta"]);

      const mainFlagCandidates: CompactMentionCandidate[] = [
        { id: "alpha", name: "Alpha", handle: "@alpha" },
        { id: "primary-assistant", name: "Zed Home", handle: "@zed", isMain: true },
      ];
      expect(filterCompactMentions(mainFlagCandidates, "", { activeSpeakerAgentId: "stripe-bot" }).items.map((c) => c.id)).toEqual([
        "primary-assistant",
        "alpha",
      ]);

      // When main itself is active (or unset), normal alphabetical order applies.
      expect(filterCompactMentions(candidates, "", { activeSpeakerAgentId: "main" }).items.map((c) => c.id)).toEqual([
        "alpha",
        "beta",
        "main",
        "stripe-bot",
      ]);
      expect(filterCompactMentions(candidates, "").items.map((c) => c.id)).toEqual(["alpha", "beta", "main", "stripe-bot"]);
    });
  });

  describe("parseActionPromptBlock", () => {
    it("parses both flat and { kind, payload } shapes", () => {
      const flat = parseActionPromptBlock({
        kind: "action_prompt",
        prompt: "  Deploy to staging?  ",
        actions: [
          { id: "deploy", label: "Deploy", style: "primary", replyText: "Yes, deploy" },
          { id: "skip", label: "Skip", style: "secondary" },
        ],
        resolvedActionId: null,
        resolvedLabel: null,
      });
      expect(flat).toEqual({
        kind: "action_prompt",
        prompt: "Deploy to staging?",
        actions: [
          { id: "deploy", label: "Deploy", style: "primary", replyText: "Yes, deploy" },
          { id: "skip", label: "Skip", style: "secondary" },
        ],
        resolvedActionId: null,
        resolvedLabel: null,
      });

      const wrapped = parseActionPromptBlock({
        kind: "action_prompt",
        payload: {
          prompt: "Approve PR?",
          actions: [{ id: "bad-no-label" }, { id: "approve", label: "Approve", style: "danger" }],
          resolvedActionId: "approve",
          resolvedLabel: "Approved",
        },
      });
      expect(wrapped).toEqual({
        kind: "action_prompt",
        prompt: "Approve PR?",
        actions: [{ id: "approve", label: "Approve", style: "danger" }],
        resolvedActionId: "approve",
        resolvedLabel: "Approved",
      });
    });

    it("rejects malformed or wrong-kind blocks", () => {
      expect(parseActionPromptBlock(null)).toBeNull();
      expect(parseActionPromptBlock({ kind: "other", prompt: "Hi", actions: [{ id: "a", label: "A" }] })).toBeNull();
      expect(parseActionPromptBlock({ kind: "action_prompt", payload: "bad" })).toBeNull();
      expect(parseActionPromptBlock({ kind: "action_prompt", prompt: "  ", actions: [{ id: "a", label: "A" }] })).toBeNull();
      expect(parseActionPromptBlock({ kind: "action_prompt", prompt: "Hi", actions: [] })).toBeNull();
      expect(parseActionPromptBlock({ kind: "action_prompt", prompt: "Hi", actions: [{ id: "", label: "A" }] })).toBeNull();
    });
  });

  describe("parseSpawnedThreadBlock", () => {
    it("parses both flat and { kind, payload } shapes", () => {
      expect(
        parseSpawnedThreadBlock({
          kind: "spawned_thread",
          threadId: 42,
          title: "Investigate churn spike",
          status: "running",
          agentId: "stripe-bot",
          agentName: "Stripe Bot",
          summary: "Checking failed invoices",
        }),
      ).toEqual({
        kind: "spawned_thread",
        threadId: 42,
        title: "Investigate churn spike",
        status: "running",
        agentId: "stripe-bot",
        agentName: "Stripe Bot",
        summary: "Checking failed invoices",
      });

      expect(
        parseSpawnedThreadBlock({
          kind: "spawned_thread",
          payload: {
            threadId: 7,
            title: "Morning PR scan",
            status: "done",
            agentId: null,
          },
        }),
      ).toEqual({
        kind: "spawned_thread",
        threadId: 7,
        title: "Morning PR scan",
        status: "done",
        agentId: null,
      });
    });

    it("rejects invalid threadId, missing required fields, or wrong kind", () => {
      expect(parseSpawnedThreadBlock({ kind: "bot_hatched", threadId: 1, title: "A", status: "open" })).toBeNull();
      expect(parseSpawnedThreadBlock({ kind: "spawned_thread", threadId: 0, title: "A", status: "open" })).toBeNull();
      expect(parseSpawnedThreadBlock({ kind: "spawned_thread", threadId: 1.5, title: "A", status: "open" })).toBeNull();
      expect(parseSpawnedThreadBlock({ kind: "spawned_thread", threadId: 1, title: "", status: "open" })).toBeNull();
      expect(parseSpawnedThreadBlock({ kind: "spawned_thread", threadId: 1, title: "A", status: "  " })).toBeNull();
    });
  });

  describe("parseBotHatchedBlock", () => {
    it("parses both flat and { kind, payload } shapes", () => {
      expect(
        parseBotHatchedBlock({
          kind: "bot_hatched",
          agentId: "pr-scout",
          name: "PR Scout",
          avatar: "scout",
          accent: "#2563eb",
          purpose: "Review open PRs every morning",
          dmRoomId: 99,
          suggestedConnector: "github",
        }),
      ).toEqual({
        kind: "bot_hatched",
        agentId: "pr-scout",
        name: "PR Scout",
        avatar: "scout",
        accent: "#2563eb",
        purpose: "Review open PRs every morning",
        dmRoomId: 99,
        suggestedConnector: "github",
      });

      expect(
        parseBotHatchedBlock({
          kind: "bot_hatched",
          payload: {
            agentId: "churn-watch",
            name: "Churn Watch",
            purpose: "Monitor Stripe cancellations",
            dmRoomId: null,
            suggestedConnector: null,
          },
        }),
      ).toEqual({
        kind: "bot_hatched",
        agentId: "churn-watch",
        name: "Churn Watch",
        purpose: "Monitor Stripe cancellations",
        dmRoomId: null,
        suggestedConnector: null,
      });
    });

    it("drops invalid dmRoomId and rejects missing required fields", () => {
      expect(
        parseBotHatchedBlock({
          kind: "bot_hatched",
          agentId: "a",
          name: "A",
          purpose: "Do work",
          dmRoomId: -5,
        }),
      ).toEqual({
        kind: "bot_hatched",
        agentId: "a",
        name: "A",
        purpose: "Do work",
      });

      expect(parseBotHatchedBlock({ kind: "bot_hatched", agentId: "", name: "A", purpose: "Do work" })).toBeNull();
      expect(parseBotHatchedBlock({ kind: "bot_hatched", agentId: "a", name: "", purpose: "Do work" })).toBeNull();
      expect(parseBotHatchedBlock({ kind: "bot_hatched", agentId: "a", name: "A", purpose: " " })).toBeNull();
      expect(parseBotHatchedBlock({ kind: "spawned_thread", agentId: "a", name: "A", purpose: "Do work" })).toBeNull();
    });
  });

  describe("parseMemoryAttributions", () => {
    it("returns an empty array for non-arrays and filters out invalid entries", () => {
      expect(parseMemoryAttributions(null)).toEqual([]);
      expect(parseMemoryAttributions("oops")).toEqual([]);
      expect(
        parseMemoryAttributions([
          null,
          { roomId: 10 },
          { label: "   " },
          { label: " Architecture sync ", roomId: 11, memoryId: "m-1", snippet: "agreed on REST" },
          { label: "Retro", roomId: -1, memoryId: null, snippet: 123 },
        ]),
      ).toEqual([
        { label: "Architecture sync", roomId: 11, memoryId: "m-1", snippet: "agreed on REST" },
        { label: "Retro", memoryId: null },
      ]);
    });
  });
});
