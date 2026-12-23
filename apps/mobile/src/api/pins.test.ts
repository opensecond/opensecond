import { describe, expect, it } from "vitest";
import { fakeApi, json } from "@/test/fakes";

describe("pinned messages API client", () => {
  it("pins and unpins a message and parses State.pinned", async () => {
    const { server, api } = fakeApi();
    const entry = {
      id: 42,
      mine: true,
      at: "2026-11-24T21:00:00.000Z",
      pinnedAt: "2026-11-24T21:01:00.000Z",
      text: "Deployment checklist",
      file: null,
    };

    server.on("POST", "/api/messages/42/pin", () => json(200, { ok: true, room: 1, pinned: [entry] }));
    server.on("DELETE", "/api/messages/42/pin", () => json(200, { ok: true, room: 1, pinned: [] }));
    server.on("GET", "/api/state", () =>
      json(200, {
        room: 1,
        rooms: [],
        on: true,
        busy: false,
        live: null,
        unread: false,
        pending: 0,
        chat: [{ id: 42, mine: true, text: "Deployment checklist", time: "1m", at: "2026-11-24T21:00:00.000Z", pinned: true }],
        earlier: false,
        issues: [],
        working: [],
        projects: [],
        goals: [],
        pinned: [entry],
      }),
    );

    const pinned = await api.chat.pinMessage(42);
    expect(pinned.ok).toBe(true);
    expect(pinned.pinned).toHaveLength(1);
    expect(pinned.pinned?.[0]?.id).toBe(42);

    const unpinned = await api.chat.unpinMessage(42);
    expect(unpinned.ok).toBe(true);
    expect(unpinned.pinned).toHaveLength(0);

    const state = await api.state.get({ room: 1, looking: true });
    expect(state.pinned).toHaveLength(1);
    expect(state.pinned?.[0]?.id).toBe(42);
    expect(state.chat[0]?.pinned).toBe(true);
  });
});
