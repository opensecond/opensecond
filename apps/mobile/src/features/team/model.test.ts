import { describe, expect, it } from "vitest";
import type { AgentRow, OpenSecondState, RoomRow } from "@/api";
import { TAB_SCREENS } from "@/navigation/tabScreens";
import {
  DOCK_ITEMS,
  buildChatList,
  buildUnifiedHomePartition,
  chatCountsSummary,
  duplicateChatNames,
  formatSearchSnippet,
  homeRows,
  isMainRow,
  partOfDay,
  rowAttention,
  searchRows,
  shortWaiting,
  sortChatsByRecency,
  splitHighlight,
  waitingCount,
  waitingPill,
  waitingSummary,
} from "./model";

const room = (id: number, extra: Partial<RoomRow> = {}): RoomRow => ({
  id,
  name: `R${id}`,
  project: id,
  unread: 0,
  needs: 0,
  busy: false,
  active: true,
  ...extra,
});

const agent = (id: string, roomId: number, extra: Partial<AgentRow> = {}): AgentRow => ({
  id,
  name: id,
  principal: "You",
  room: roomId,
  enabled: true,
  pendingApprovals: 0,
  ...extra,
});

const needs = (total: number) => ({ total, later: 0, tasks: total, subtasks: 0, sessions: 0, approvals: 0 });

const state = (extra: Partial<OpenSecondState> = {}): OpenSecondState =>
  ({
    rooms: [
      room(1, { project: null, name: "Main", last: "Done with the draft", lastAt: "2026-12-20T09:00:00Z" }),
      room(5, { project: null, name: "Coder room", busy: true }),
      room(7, { name: "launch", space: 2 }),
      room(8, { name: "archive me", status: "archived", active: false }),
    ],
    agents: [agent("coder-bot", 5, { name: "Builder" })],
    emberName: { name: "Juniper", custom: true },
    ...extra,
  }) as OpenSecondState;

describe("the home list", () => {
  it("lists your assistant first as the lead, then each teammate, then the open channels", () => {
    const rows = homeRows(state(), new Set());
    expect(rows.map((r) => [r.name, r.kind, r.role])).toEqual([
      ["Juniper", "teammate", "lead"],
      ["Builder", "teammate", "coder"],
      ["launch", "channel", null],
    ]);
    expect(rows[0]!.preview).toBe("Done with the draft");
    expect(rows[1]!.state).toBe("working");
  });

  it("puts a sun dot and a short waiting line on a row that waits on you", () => {
    const ask = "Approve the March invoice for the design studio before it is sent on Friday morning to the client";
    const s = state({ needs: needs(2), rooms: state().rooms!.map((r) => (r.id === 1 ? { ...r, ask } : r)) });
    const lead = homeRows(s, new Set())[0]!;
    expect(lead).toMatchObject({ waiting: 2, state: "waiting" });
    expect(lead.waitingPreview!.length).toBeLessThanOrEqual(60);
    expect(lead.waitingPreview).toMatch(/^Approve the March invoice.*…$/);
    expect(homeRows(state(), new Set())[0]).toMatchObject({ waiting: 0, waitingPreview: null });
  });

  it("shows one Space's rows, your lead in every one", () => {
    expect(homeRows(state(), new Set(), 2).map((r) => r.name)).toEqual(["Juniper", "Builder", "launch"]);
    const elsewhere = state({ rooms: state().rooms!.map((r) => (r.id === 5 ? { ...r, space: 3 } : r)) });
    expect(homeRows(elsewhere, new Set(), 2).map((r) => r.name)).toEqual(["Juniper", "launch"]);
  });

  it("finds rows by every word typed, in any case", () => {
    const rows = homeRows(state(), new Set());
    expect(searchRows(rows, "").length).toBe(rows.length);
    expect(searchRows(rows, "BUILD").map((r) => r.name)).toEqual(["Builder"]);
    expect(searchRows(rows, "done draft").map((r) => r.name)).toEqual(["Juniper"]);
    expect(searchRows(rows, "nothing like it")).toEqual([]);
  });

  it("shortens a waiting line at a word, and leaves a short one whole", () => {
    expect(shortWaiting("  Pick a date ")).toBe("Pick a date");
    expect(shortWaiting(null)).toBeNull();
    expect(shortWaiting("word ".repeat(30), 20)).toBe("word word word word…");
  });
});

describe("the Waiting pill", () => {
  it("is not there at all while nothing waits", () => {
    expect(waitingPill(0)).toBeNull();
    expect(waitingPill(-1)).toBeNull();
    expect(waitingPill(Number.NaN)).toBeNull();
  });

  it("counts what waits as Waiting (N), and says what a tap does", () => {
    expect(waitingPill(1)).toEqual({ label: "Waiting (1)", accessibilityLabel: "1 thing waits on you. Opens them one by one." });
    expect(waitingPill(3)!.label).toBe("Waiting (3)");
    expect(waitingPill(140)!.label).toBe("Waiting (99+)");
  });

  it("counts as the old badge did, the server's one count when it sends one", () => {
    expect(waitingCount(state({ needs: needs(4) }), new Set())).toBe(4);
    expect(waitingCount(state(), new Set())).toBe(0);
  });
});

describe("the bottom of the screen", () => {
  it("lists Chats (Home) and You tabs, with no Chat, More, NeedsYou, or Tasks tab", () => {
    expect(DOCK_ITEMS.map((d) => d.label)).toEqual(["Apps", "Search"]);
    expect(TAB_SCREENS).toEqual(["Home", "You"]);
    const names: readonly string[] = TAB_SCREENS;
    expect(names).not.toContain("Chat");
    expect(names).not.toContain("More");
    expect(names).not.toContain("NeedsYou");
    expect(names).not.toContain("Tasks");
  });

  it("names who waits after the Waiting pill's count, three at most", () => {
    const r = (name: string, waiting: number) => ({ name, waiting }) as Parameters<typeof waitingSummary>[0][number];
    expect(waitingSummary([r("Coder", 0)])).toBeNull();
    expect(waitingSummary([r("Lead", 1), r("Coder", 2), r("Scout", 0)])).toBe("Lead, Coder");
    expect(waitingSummary([r("A", 1), r("B", 1), r("C", 1), r("D", 1), r("E", 1)])).toBe("A, B, C +2");
  });

  it("greets by the part of the day", () => {
    expect([partOfDay(6), partOfDay(11), partOfDay(12), partOfDay(16), partOfDay(17), partOfDay(2)]).toEqual([
      "morning",
      "morning",
      "afternoon",
      "afternoon",
      "evening",
      "evening",
    ]);
  });
});

describe("a channel's icon", () => {
  const channelRow = (extra: Partial<RoomRow> = {}) =>
    homeRows(state({ rooms: [room(1, { project: null, name: "Main" }), room(7, { name: "launch", ...extra })] }), new Set()).find(
      (r) => r.room === 7,
    )!;

  it("is the one you set on it, never the face of a bot in it", () => {
    const icon = { kind: "badge" as const, glyph: "🚀", color: "#E0501E" };
    const agents = [{ agent: "main", name: "Main", mode: "active" as const, lanePolicy: "per_channel", role: "member" }];
    const notifications = { mode: "all", priority: "normal", sound: "default", preview: "full", icon };
    expect(channelRow({ agents, notifications })).toMatchObject({ kind: "channel", role: null, icon });
  });

  it("is left to its default emblem while you set none", () => {
    expect(channelRow()).toMatchObject({ kind: "channel", role: null, icon: null });
  });

  it("is nothing a teammate has: it wears its face", () => {
    expect(homeRows(state(), new Set())[0]).toMatchObject({ kind: "teammate", role: "lead", icon: null });
  });
});

describe("calm Home supervision filtering", () => {
  it("hides team_drawer nested specialists and bubbles escalated or hard-brake agents", () => {
    const s = state({
      rooms: [
        room(1, { project: null, name: "Main" }),
        room(5, { name: "Eng Lead" }),
        room(6, { name: "QA Bot" }),
        room(7, { name: "Lint Bot" }),
      ],
      agents: [
        agent("eng-lead", 5, {
          name: "Eng Lead",
          surface: "home_direct",
          workSummary: { needsYou: 0, homeDirect: 1, teamDrawer: 0, escalated: 0, active: 0, directReports: 2, descendants: 2 },
        }),
        agent("qa-bot", 6, { name: "QA Bot", reportsTo: "eng-lead", surface: "team_drawer", drawerLead: "eng-lead" }),
        agent("lint-bot", 7, {
          name: "Lint Bot",
          reportsTo: "eng-lead",
          surface: "needs_you",
          escalationNote: "Budget brake reached",
          budget: { limitCents: 500, ownSpentCents: 500, subtreeSpentCents: 500, utilizationPct: 100, brake: "hard_brake" },
        }),
      ],
    });
    const rows = homeRows(s, new Set());
    expect(rows.map((r) => r.name)).toEqual(["Juniper", "Eng Lead", "Lint Bot"]);
    const lint = rows.find((r) => r.name === "Lint Bot")!;
    expect(lint.waiting).toBeGreaterThan(0);
    expect(lint.waitingPreview).toBe("Budget brake reached");
    const lead = rows.find((r) => r.name === "Eng Lead")!;
    expect(lead.preview).toContain("2 reports");
  });
});

describe("chats bottom bar counts, disambiguation, and live search", () => {
  const multiState = (): OpenSecondState =>
    ({
      rooms: [
        room(1, { project: null, name: "Main", unread: 2, last: "Search vendor quote?", lastAt: "2026-12-25T10:00:00Z" }),
        room(10, { name: "groceries", space: 2, unread: 2, last: "Milk and coffee", lastAt: "2026-12-25T09:30:00Z" }),
        room(11, { name: "launch", space: 1, unread: 0, last: "Ready to ship", lastAt: "2026-12-25T09:20:00Z" }),
        room(12, { name: "issues", space: 1, unread: 0, lastAt: "2026-12-25T09:10:00Z" }),
        room(13, { name: "issues", space: 3, unread: 0, lastAt: "2026-12-25T08:10:00Z" }),
        room(14, { name: "design", space: 1, unread: 1, last: "Updated drawer", lastAt: "2026-12-25T07:40:00Z" }),
      ],
      agents: [],
      issues: [
        { id: 101, key: "OS-101", title: "Space 1 ask", status: "waiting", owner: "assistant", spaceId: 1, channelId: 11 },
        { id: 102, key: "OS-102", title: "Space 3 work", status: "todo", owner: "assistant", spaceId: 3, channelId: 13 },
      ],
      emberName: { name: "Juniper", custom: true },
    }) as unknown as OpenSecondState;

  it("keeps each Space's channels scoped without hardcoded domain issue aggregation in Core", () => {
    const rows = homeRows(multiState(), new Set(), null);
    const s1Issues = rows.find((r) => r.room === 12)!;
    const s3Issues = rows.find((r) => r.room === 13)!;
    expect(s1Issues.space).toBe(1);
    expect(s3Issues.space).toBe(3);
    expect(s1Issues.isIssues).toBe(false);
    expect(s3Issues.isIssues).toBe(false);
  });

  it("counts Chats badge and Space chips consistently, excluding main and # issues aggregate waiting", () => {
    const rows = homeRows(multiState(), new Set(), null).map((r) => (r.room === 11 ? { ...r, waiting: 1 } : r));
    const counts = chatCountsSummary({
      allRows: rows,
      spaces: [{ id: 1 }, { id: 2 }, { id: 3 }],
      mainRoomId: 1,
      mainRing: { needsCount: 2 },
    });
    expect(counts.chatsBadge).toBe(3); // groceries (unread), launch (waiting), design (unread)
    expect(counts.bySpace.get(1)).toBe(2); // launch + design (issues excluded from double-count)
    expect(counts.bySpace.get(2)).toBe(1); // groceries
    expect(counts.bySpace.get(3)).toBe(0);
    expect(counts.mainWaiting).toBe(2);
    expect(counts.mainUnread).toBe(2);

    // Muting a room clears its unread attention.
    const muted = chatCountsSummary({
      allRows: rows,
      spaces: [{ id: 1 }, { id: 2 }, { id: 3 }],
      mainRoomId: 1,
      mutedRooms: new Set([10, 1]),
    });
    expect(muted.chatsBadge).toBe(2);
    expect(muted.bySpace.get(2)).toBe(0);
    expect(muted.mainUnread).toBe(0);
    expect(rowAttention({ isIssues: true, waiting: 3, unread: 0 })).toBeNull();
    expect(rowAttention({ isIssues: false, waiting: 1, unread: 2 })).toEqual({ kind: "waiting", count: 1 });
  });

  it("flags only duplicate chat names for Space tags", () => {
    const rows = homeRows(multiState(), new Set(), null);
    const dupes = duplicateChatNames(rows);
    expect([...dupes]).toEqual(["issues"]);
  });

  it("excludes main in browse, includes main in search, respects Space chip, and ranks name hits first", () => {
    const rows = homeRows(multiState(), new Set(), null);
    const browseAll = buildChatList({ allRows: rows, space: null, query: "", mainRoomId: 1 });
    expect(browseAll.entries.some((e) => isMainRow(e.row, 1))).toBe(false);
    expect(browseAll.entries.map((e) => e.row.room)).toEqual([10, 11, 12, 13, 14]);

    const searchMain = buildChatList({ allRows: rows, space: 2, query: "jun", mainRoomId: 1 });
    expect(searchMain.entries.map((e) => e.row.name)).toEqual(["Juniper"]);

    const searchMsg = buildChatList({
      allRows: rows,
      space: null,
      query: "typesense",
      mainRoomId: 1,
      chatMessages: {
        11: [{ id: 500, text: "Let's evaluate Typesense pricing for search today", mine: false, at: "2026-12-25T09:15:00Z", time: "9:15" }],
      },
      mirrorHits: new Map([
        [14, { roomId: 14, messageId: 600, text: "Typesense icons look sharp", mine: true, createdAt: "2026-12-25T09:00:00Z" }],
      ]),
    });
    expect(searchMsg.entries.map((e) => [e.row.room, e.matchedMessageId])).toEqual([
      [11, 500],
      [14, 600],
    ]);
    expect(searchMsg.entries[1]!.matchedSnippet).toBe("You: Typesense icons look sharp");

    const emptyInSpace = buildChatList({ allRows: rows, space: 2, query: "design", mainRoomId: 1 });
    expect(emptyInSpace.entries).toEqual([]);
    expect(emptyInSpace.otherSpacesCount).toBe(1);
  });

  it("sorts by recency, trims long snippets cleanly, and splits highlight ranges", () => {
    const rows = homeRows(multiState(), new Set(), null);
    expect(sortChatsByRecency([rows[3]!, rows[0]!]).map((r) => r.room)).toEqual([1, 12]);
    expect(formatSearchSnippet("a long intro sentence before the word Typesense appears right here", "typesense", false)).toMatch(
      /^….*Typesense/,
    );
    expect(splitHighlight("Hello Typesense world", "typesense")).toEqual([
      { text: "Hello ", match: false },
      { text: "Typesense", match: true },
      { text: " world", match: false },
    ]);
  });

  it("keeps groupFaces ordered Lead-first + join order across new messages, Space filters, and search", () => {
    const members = [
      { agent: "theo", name: "Theo", mode: "active", lanePolicy: "per_channel", role: "member", joinedAt: "2026-12-01T10:00:00Z" },
      { agent: "elena", name: "Elena", mode: "active", lanePolicy: "per_channel", role: "member", joinedAt: "2026-12-01T11:00:00Z" },
      {
        agent: "sam",
        name: "Sam",
        mode: "active",
        lanePolicy: "per_channel",
        role: "member",
        isLead: true,
        joinedAt: "2026-12-04T09:00:00Z",
      },
    ];
    const before = {
      rooms: [
        room(1, { project: null, name: "Main" }),
        room(20, { name: "product-launch", space: 1, last: "First line", lastAt: "2026-12-25T09:00:00Z", agents: members }),
      ],
      agents: [],
    } as unknown as OpenSecondState;

    const after = {
      rooms: [
        room(1, { project: null, name: "Main" }),
        room(20, {
          name: "product-launch",
          space: 1,
          unread: 4,
          working: ["elena"],
          last: "Elena just replied!",
          lastAt: "2026-12-25T12:00:00Z",
          agents: members,
        }),
      ],
      agents: [],
    } as unknown as OpenSecondState;

    const rowsBefore = homeRows(before, new Set(), null);
    const rowsAfter = homeRows(after, new Set(), null);
    expect(rowsBefore.find((r) => r.room === 20)!.groupFaces!.map((f) => f.id)).toEqual(["sam", "theo", "elena"]);
    expect(rowsAfter.find((r) => r.room === 20)!.groupFaces).toEqual(rowsBefore.find((r) => r.room === 20)!.groupFaces);

    const filtered = buildChatList({ allRows: rowsAfter, space: 1, query: "", mainRoomId: 1 });
    expect(filtered.entries[0]!.row.groupFaces!.map((f) => f.id)).toEqual(["sam", "theo", "elena"]);

    const searched = buildChatList({ allRows: rowsAfter, space: 1, query: "replied", mainRoomId: 1 });
    expect(searched.entries[0]!.row.groupFaces!.map((f) => f.id)).toEqual(["sam", "theo", "elena"]);
  });
});

describe("unified list (direct 1:1 threads, device search, folds)", () => {
  const nowMs = Date.parse("2026-12-31T12:00:00Z");
  const unifiedState = (): OpenSecondState =>
    ({
      rooms: [
        room(1, { project: null, name: "Main", last: "Hey there", lastAt: "2026-12-31T11:55:00Z" }),
        room(20, {
          name: "Fix Stripe webhook retry",
          kind: "bounded",
          task: 42,
          space: 1,
          providerDriver: "claude",
          projectName: "acme-billing",
          deviceName: "Office PC",
          deviceOnline: true,
          branch: "fix/webhook-retry",
          prNumber: 412,
          prState: "open",
          needs: 1,
          ask: "Should retries back off exponentially?",
          lastAt: "2026-12-31T11:50:00Z",
        }),
        room(21, {
          name: "Refactor sync parser",
          kind: "bounded",
          space: 1,
          providerDriver: "openai",
          projectName: "opensecond",
          deviceIsCloud: true,
          busy: true,
          doing: "Running vitest suite",
          prNumber: 96,
          prState: "merged",
          lastAt: "2026-12-31T11:40:00Z",
        }),
        room(22, {
          name: "Noor",
          space: 1,
          last: "Booked the dentist for Tuesday",
          lastAt: "2026-12-31T11:30:00Z",
        }),
        room(23, {
          name: "Scout",
          space: 1,
          last: "Old digest from last month",
          lastAt: "2026-12-01T09:00:00Z",
        }),
        room(24, {
          name: "Archive Bot",
          space: 1,
          last: "Standing by",
          lastAt: "2026-12-31T11:00:00Z",
        }),
        room(25, {
          name: "Ship dark mode tokens",
          kind: "bounded",
          task: 88,
          space: 1,
          providerDriver: "gemini",
          projectName: "design-tokens",
          deviceName: "MacBook",
          settled: true,
          last: "Merged into main",
          lastAt: "2026-12-30T18:00:00Z",
        }),
      ],
      agents: [
        agent("noor", 22, { name: "Noor", lastActiveAt: "2026-12-31T11:30:00Z" }),
        agent("scout", 23, { name: "Scout", lastActiveAt: "2026-12-01T09:00:00Z" }),
        agent("archive-bot", 24, { name: "Archive Bot", surface: "team_drawer", lastActiveAt: "2026-12-31T11:00:00Z" }),
      ],
      emberName: { name: "OpenSecond", custom: true },
    }) as unknown as OpenSecondState;

  it("includes direct 1:1 threads alongside bot chats and folds quiet bots and finished threads", () => {
    const part = buildUnifiedHomePartition(unifiedState(), new Set(), null, { nowMs });

    expect(part.main?.room).toBe(1);
    expect(part.active.map((r) => [r.room, r.circleOwner, r.circleProvider, r.unifiedStatus])).toEqual([
      [20, "model", "claude", "needs_you"],
      [21, "model", "openai", "working"],
      [22, "bot", null, "idle"],
    ]);
    expect(part.active[0]).toMatchObject({
      projectName: "acme-billing",
      deviceName: "Office PC",
      prNumber: 412,
      prState: "open",
      waitingPreview: "Should retries back off exponentially?",
    });
    expect(part.active[1]).toMatchObject({
      deviceIsCloud: true,
      prNumber: 96,
      prState: "merged",
    });

    // Quiet bots fold holds stale bots (>7 days) and team_drawer bots.
    expect(part.quietBots.map((r) => r.room).sort((a, b) => a - b)).toEqual([23, 24]);

    // Finished fold holds settled threads.
    expect(part.finished.map((r) => r.room)).toEqual([25]);
    expect(part.finished[0]).toMatchObject({ circleOwner: "model", circleProvider: "gemini", settled: true });

    // Main is excluded from empty-query home browse but present in searchable pool.
    const browse = buildChatList({ allRows: part.active, space: null, query: "", mainRoomId: 1 });
    expect(browse.entries.map((e) => e.row.room)).toEqual([20, 21, 22]);
  });

  it("matches device, project, branch, #PR, and provider names across active, quiet, and finished rows", () => {
    const part = buildUnifiedHomePartition(unifiedState(), new Set(), null, { nowMs });
    const pool = [...(part.main ? [part.main] : []), ...part.active, ...part.quietBots, ...part.finished];

    expect(buildChatList({ allRows: pool, space: null, query: "office", mainRoomId: 1 }).entries.map((e) => e.row.room)).toEqual([20]);
    expect(buildChatList({ allRows: pool, space: null, query: "acme-billing", mainRoomId: 1 }).entries.map((e) => e.row.room)).toEqual([
      20,
    ]);
    expect(buildChatList({ allRows: pool, space: null, query: "webhook-retry", mainRoomId: 1 }).entries.map((e) => e.row.room)).toEqual([
      20,
    ]);
    expect(buildChatList({ allRows: pool, space: null, query: "#412", mainRoomId: 1 }).entries.map((e) => e.row.room)).toEqual([20]);
    expect(buildChatList({ allRows: pool, space: null, query: "acme office", mainRoomId: 1 }).entries.map((e) => e.row.room)).toEqual([20]);
    expect(buildChatList({ allRows: pool, space: null, query: "macbook", mainRoomId: 1 }).entries.map((e) => e.row.room)).toEqual([25]);
    expect(buildChatList({ allRows: pool, space: null, query: "scout", mainRoomId: 1 }).entries.map((e) => e.row.room)).toEqual([23]);
    expect(buildChatList({ allRows: pool, space: null, query: "opensecond", mainRoomId: 1 }).entries.map((e) => e.row.room)).toEqual([
      1, 21,
    ]);
    expect(searchRows(pool, "office").map((r) => r.room)).toEqual([20]);
  });
});
