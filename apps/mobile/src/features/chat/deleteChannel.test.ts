import { beforeEach, describe, expect, it, vi } from "vitest";
import { Alert } from "react-native";
import { createApi, followRoomLive, OpenSecondHttp, ROOMS_EVENT, type RoomRow, type RoomsEvent } from "@/api";
import { confirmDeleteChannel } from "./deleteChannel";
import { roomActions } from "./rooms";

vi.mock("react-native", () => ({
  Alert: { alert: vi.fn() },
}));

function makeRoom(id: number, extra: Partial<RoomRow> = {}): RoomRow {
  return {
    id,
    name: `channel-${id}`,
    project: id,
    unread: 0,
    needs: 0,
    busy: false,
    active: true,
    ...extra,
  };
}

describe("delete channel mobile flow", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("shows Delete channel alongside Archive for project and standalone channels, and hides it when onDelete is omitted", () => {
    const onDelete = vi.fn();
    const base = {
      starred: false,
      star: vi.fn(),
      notifications: vi.fn(),
      apply: vi.fn(),
    };

    const projectActions = roomActions(makeRoom(4, { project: 9 }), { ...base, onDelete });
    expect(projectActions.map((a) => a.label)).toContain("Archive");
    expect(projectActions.at(-1)).toMatchObject({ label: "Delete channel", icon: "trash-outline", destructive: true });

    const standaloneActions = roomActions(makeRoom(5, { project: null }), { ...base, onDelete });
    expect(standaloneActions.at(-1)).toMatchObject({ label: "Delete channel", icon: "trash-outline", destructive: true });

    const protectedActions = roomActions(makeRoom(1, { project: null, name: "Main" }), base);
    expect(protectedActions.map((a) => a.label)).not.toContain("Delete channel");
  });

  it("prompts with a native destructive Alert and runs onConfirm only when Delete is pressed", () => {
    const onConfirm = vi.fn();
    confirmDeleteChannel("design", onConfirm);

    expect(Alert.alert).toHaveBeenCalledTimes(1);
    const [title, message, buttons] = vi.mocked(Alert.alert).mock.calls[0]!;
    expect(title).toBe("Delete #design?");
    expect(message).toContain("permanently deletes");
    expect(buttons).toHaveLength(2);
    expect(buttons![0]).toMatchObject({ text: "Cancel", style: "cancel" });
    expect(buttons![1]).toMatchObject({ text: "Delete", style: "destructive" });

    buttons![0]!.onPress?.();
    expect(onConfirm).not.toHaveBeenCalled();

    buttons![1]!.onPress?.();
    expect(onConfirm).toHaveBeenCalledTimes(1);
  });

  it("calls DELETE /api/rooms/{id} via api.scopes.deleteRoom", async () => {
    const calls: { url: string; method: string }[] = [];
    const http = new OpenSecondHttp({
      baseUrl: () => "http://127.0.0.1:18990",
      auth: { accessToken: async () => "tok", currentAccess: () => "tok", noteResponse: () => undefined },
      fetch: async (url, init) => {
        calls.push({ url: String(url), method: init?.method ?? "GET" });
        return new Response(JSON.stringify({ ok: true }), { status: 200, headers: { "Content-Type": "application/json" } });
      },
    });
    const api = createApi(http);
    const res = await api.scopes.deleteRoom(12);
    expect(res).toEqual({ ok: true });
    expect(calls).toEqual([{ url: "http://127.0.0.1:18990/api/rooms/12", method: "DELETE" }]);
  });

  it("dispatches event: rooms deleted payloads in followRoomLive", async () => {
    const controller = new AbortController();
    const received: RoomsEvent[] = [];
    const payload: RoomsEvent = {
      room: 12,
      kind: "deleted",
      name: "design",
      archived: false,
      at: "2026-12-21T20:00:00.000Z",
    };
    const sse = `event: ${ROOMS_EVENT}\ndata: ${JSON.stringify(payload)}\n\n`;
    const http = new OpenSecondHttp({
      baseUrl: () => "http://127.0.0.1:18990",
      auth: { accessToken: async () => "tok", currentAccess: () => "tok", noteResponse: () => undefined },
      fetch: async () =>
        new Response(
          new ReadableStream({
            start(stream) {
              stream.enqueue(new TextEncoder().encode(sse));
              stream.close();
            },
          }),
          { status: 200, headers: { "Content-Type": "text/event-stream" } },
        ),
    });

    await followRoomLive(http, 12, () => undefined, {
      signal: controller.signal,
      retryMs: 0,
      onRooms: (evt) => {
        received.push(evt);
        controller.abort();
      },
    });
    expect(received).toEqual([payload]);
  });
});
