import { describe, expect, it, vi } from "vitest";
import { LOOKING_HEADER, type OpenSecondState } from "@/api";
import { fakeApi, json } from "@/test/fakes";

const state = (room: number, text: string) =>
  ({ on: true, busy: false, room, chat: [{ id: 1, mine: false, text, time: "10:00" }] }) as unknown as OpenSecondState;

describe("GET /api/state", () => {
  it("sends the room's ETag back and returns the same object on 304", async () => {
    const { server, api } = fakeApi();
    const answers = [
      json(200, state(1, "a"), { ETag: '"t1"' }),
      json(304, null, { ETag: '"t1"' }),
      json(200, state(1, "b"), { ETag: '"t2"' }),
    ];
    server.on("GET", "/api/state", () => answers.shift()!);

    const first = await api.state.get({ room: 1, looking: true });
    const second = await api.state.get({ room: 1, looking: false });
    const third = await api.state.get({ room: 1, looking: false });

    const sent = server.to("/api/state");
    expect(sent[0]!.headers["if-none-match"]).toBeUndefined();
    expect(sent[0]!.headers[LOOKING_HEADER.toLowerCase()]).toBe("1");
    expect(sent[1]!.headers["if-none-match"]).toBe('"t1"');
    expect(sent[1]!.headers[LOOKING_HEADER.toLowerCase()]).toBeUndefined();
    expect(second).toBe(first);
    expect(third.chat[0]!.text).toBe("b");
    expect(sent[2]!.headers["if-none-match"]).toBe('"t1"');
  });

  it("keeps tags per room, and forgets them on reset", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/state", (r) => {
      const room = Number(r.url.searchParams.get("room"));
      return json(200, state(room, "x"), { ETag: `"room-${room}"` });
    });
    await api.state.get({ room: 1, looking: false });
    await api.state.get({ room: 4, looking: false });
    await api.state.get({ room: 1, looking: false });
    api.state.reset();
    await api.state.get({ room: 4, looking: false });
    expect(server.to("/api/state").map((r) => r.headers["if-none-match"])).toEqual([undefined, undefined, '"room-1"', undefined]);
  });

  it("asks for the phone's shape, and takes a state kept from an earlier run when it is unchanged", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/state", (r) =>
      r.headers["if-none-match"] === '"kept"' ? json(304, null, { ETag: '"kept"' }) : json(200, state(1, "new"), { ETag: '"new"' }),
    );
    const kept = state(1, "kept");
    api.state.keep(1, '"kept"', kept);
    expect(await api.state.get({ room: 1, looking: false })).toBe(kept);
    expect(api.state.tagOf(1)).toBe('"kept"');
    expect(api.state.tagOf(2)).toBeNull();
    expect(server.to("/api/state")[0]!.url.searchParams.get("slim")).toBe("1");
  });

  it("fails on a 304 it has nothing for", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/state", () => json(304, null));
    await expect(api.state.get({ room: 1, looking: false })).rejects.toMatchObject({ status: 304 });
  });

  it("reads queued messages and sends busySendMode / queue actions via settings", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/state", () =>
      json(200, {
        ...state(1, "Working"),
        busy: true,
        busySendMode: "queue",
        queued: [{ id: 44, text: "Queued item", at: "2026-01-01T00:00:00.000Z" }],
      }),
    );
    server.on("POST", "/api/settings", () => json(200, { ok: true, ...state(1, "Done") }));

    const fetched = await api.state.get({ room: 1, looking: true });
    expect(fetched.busySendMode).toBe("queue");
    expect(fetched.queued).toEqual([{ id: 44, text: "Queued item", at: "2026-01-01T00:00:00.000Z" }]);

    await api.settings.apply({ busySendMode: "interrupt" });
    await api.settings.apply({ queueCancel: { room: 1, message: 44 } });
    await api.settings.apply({ queueRunNow: { room: 1, message: 45 } });

    const bodies = server.to("/api/settings").map((r) => r.body);
    expect(bodies).toEqual([
      { busySendMode: "interrupt" },
      { queueCancel: { room: 1, message: 44 } },
      { queueRunNow: { room: 1, message: 45 } },
    ]);
  });

  it("hydrates roomContext and showContextIndicator and updates toggle via settings", async () => {
    const { server, api } = fakeApi();
    const roomContext = {
      usedTokens: 42_500,
      maxTokens: 200_000,
      percent: 21,
      inputTokens: 2_500,
      cacheReadTokens: 38_000,
      cacheWriteTokens: 2_000,
      model: "claude-sonnet-4-6",
      estimated: false,
      compactedAt: "2026-12-03T10:15:00.000Z",
      updatedAt: "2026-12-03T11:00:00.000Z",
    };
    server.on("GET", "/api/state", () =>
      json(200, {
        ...state(1, "Ready"),
        showContextIndicator: false,
        roomContext,
      }),
    );
    server.on("POST", "/api/settings", () => json(200, { ok: true, ...state(1, "Ready"), showContextIndicator: true, roomContext }));

    const fetched = await api.state.get({ room: 1, looking: true });
    expect(fetched.showContextIndicator).toBe(false);
    expect(fetched.roomContext).toEqual(roomContext);

    const updated = await api.settings.apply({ showContextIndicator: true });
    expect(updated.showContextIndicator).toBe(true);
    expect(server.to("/api/settings")[0]?.body).toEqual({ showContextIndicator: true });
  });

  it("ignores out-of-order responses so an older ETag never overwrites a newer one", async () => {
    const { server, api } = fakeApi();
    const resolvers: ((res: Response) => void)[] = [];
    server.on(
      "GET",
      "/api/state",
      () =>
        new Promise<Response>((resolve) => {
          resolvers.push(resolve);
        }),
    );

    const firstReq = api.state.get({ room: 2, looking: true });
    const secondReq = api.state.get({ room: 2, looking: true });
    await vi.waitFor(() => expect(resolvers).toHaveLength(2));

    // Newer request settles first with the fresh reply.
    resolvers[1]!(json(200, state(2, "fresh"), { ETag: '"fresh"' }));
    await secondReq;
    expect(api.state.tagOf(2)).toBe('"fresh"');

    // Older request settles late with stale content; ETag must stay "fresh".
    resolvers[0]!(json(200, state(2, "stale"), { ETag: '"stale"' }));
    await firstReq;
    expect(api.state.tagOf(2)).toBe('"fresh"');

    // Subsequent fetch sends "fresh", never "stale".
    const thirdReq = api.state.get({ room: 2, looking: true });
    await vi.waitFor(() => expect(resolvers).toHaveLength(3));
    resolvers[2]!(json(304, null, { ETag: '"fresh"' }));
    const res = await thirdReq;
    expect(res.chat[0]?.text).toBe("fresh");
    expect(server.to("/api/state")[2]?.headers["if-none-match"]).toBe('"fresh"');
  });
});
