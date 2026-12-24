import { describe, expect, it, vi } from "vitest";
import type { RoomRow } from "@/api";
import {
  ANDROID_BASE_CHANNELS,
  buildRoomChannelSpec,
  channelIdForPrefs,
  createAndroidChannelSyncState,
  syncBaseAndroidChannels,
  syncRoomAndroidChannels,
  type AndroidChannelSpec,
} from "./channels";
import { parsePushMetadata, parseRoomIconMetadata, roomLinkFromMetadata } from "./metadata";

describe("Android notification channels", () => {
  it("registers all 9 canonical channels matching the server FCM channel IDs", () => {
    expect(ANDROID_BASE_CHANNELS.map((c) => c.id)).toEqual([
      "opensecond",
      "opensecond_passive",
      "opensecond_urgent",
      "opensecond_silent",
      "opensecond_chime",
      "opensecond_ember",
      "opensecond_pulse",
      "opensecond_glass",
      "opensecond_knock",
    ]);

    expect(channelIdForPrefs({ sound: "default", priority: "normal" })).toBe("opensecond");
    expect(channelIdForPrefs({ sound: "default", priority: "passive" })).toBe("opensecond_passive");
    expect(channelIdForPrefs({ sound: "default", priority: "time_sensitive" })).toBe("opensecond_urgent");
    expect(channelIdForPrefs({ sound: "silent", priority: "time_sensitive" })).toBe("opensecond_silent");
    expect(channelIdForPrefs({ sound: "chime", priority: "normal" })).toBe("opensecond_chime");
    expect(channelIdForPrefs({ sound: "ember", priority: "normal" })).toBe("opensecond_ember");
    expect(channelIdForPrefs({ sound: "pulse", priority: "normal" })).toBe("opensecond_pulse");
    expect(channelIdForPrefs({ sound: "glass", priority: "normal" })).toBe("opensecond_glass");
    expect(channelIdForPrefs({ sound: "knock", priority: "normal" })).toBe("opensecond_knock");

    // Preset channels keep native expo-notifications sound as "default" (or null for silent) without triggering missing raw-resource errors.
    const silent = ANDROID_BASE_CHANNELS.find((c) => c.id === "opensecond_silent");
    const chime = ANDROID_BASE_CHANNELS.find((c) => c.id === "opensecond_chime");
    expect(silent?.sound).toBeNull();
    expect(silent?.soundPreset).toBeNull();
    expect(chime?.sound).toBe("default");
    expect(chime?.soundPreset).toBe("chime");
  });

  it("builds per-room Android channels and deduplicates/deletes cleanly on sync", async () => {
    const cache = createAndroidChannelSyncState();
    const setChannel = vi.fn(async (_spec: AndroidChannelSpec) => undefined);
    const deleteChannel = vi.fn(async (_id: string) => undefined);

    await syncBaseAndroidChannels(setChannel, cache);
    expect(setChannel).toHaveBeenCalledTimes(9);
    await syncBaseAndroidChannels(setChannel, cache);
    expect(setChannel).toHaveBeenCalledTimes(9);

    const rooms: Pick<RoomRow, "id" | "name" | "notifications">[] = [
      { id: 1, name: "Main", notifications: null },
      {
        id: 2,
        name: "Ops",
        notifications: {
          mode: "important",
          priority: "time_sensitive",
          sound: "chime",
          preview: "full",
          customTitle: "Prod Ops",
          icon: { kind: "badge", glyph: "🔥", color: "#E0501E" },
        },
      },
      {
        id: 5,
        name: "Quiet",
        notifications: {
          mode: "muted",
          mutedUntil: null,
          priority: "normal",
          sound: "default",
          preview: "hidden",
        },
      },
    ];

    const opsSpec = buildRoomChannelSpec(rooms[1]!, rooms[1]!.notifications!);
    expect(opsSpec).toEqual({
      id: "opensecond_room_2",
      name: "Prod Ops",
      description: "Notifications for Ops",
      importance: "max",
      soundPreset: "chime",
      sound: "default",
      enableVibrate: true,
      bypassDnd: true,
      lightColor: "#E0501E",
    });

    const quietSpec = buildRoomChannelSpec(rooms[2]!, rooms[2]!.notifications!);
    expect(quietSpec).toMatchObject({
      id: "opensecond_room_5",
      importance: "low",
      soundPreset: null,
      sound: null,
      enableVibrate: false,
      bypassDnd: false,
    });

    setChannel.mockClear();
    await syncRoomAndroidChannels(rooms, setChannel, deleteChannel, cache);
    expect(setChannel).toHaveBeenCalledTimes(2);
    expect(deleteChannel).not.toHaveBeenCalled();

    // Unchanged state makes zero native calls.
    await syncRoomAndroidChannels(rooms, setChannel, deleteChannel, cache);
    expect(setChannel).toHaveBeenCalledTimes(2);

    // Reverting room 5 back to defaults deletes its room-specific channel.
    await syncRoomAndroidChannels([rooms[0]!, rooms[1]!, { id: 5, name: "Quiet", notifications: null }], setChannel, deleteChannel, cache);
    expect(deleteChannel).toHaveBeenCalledWith("opensecond_room_5");
  });
});

describe("push notification metadata parsing", () => {
  it("parses badge & image room_icon from both APNs objects and FCM JSON strings", () => {
    expect(parseRoomIconMetadata({ kind: "badge", glyph: "🔥", color: "#e0501e" })).toEqual({
      kind: "badge",
      glyph: "🔥",
      color: "#E0501E",
    });
    expect(parseRoomIconMetadata('{"kind":"image","path":"avatars/ops.png"}')).toEqual({
      kind: "image",
      path: "avatars/ops.png",
    });
    expect(parseRoomIconMetadata('{"kind":"image","path":"../escape.png"}')).toBeNull();
    expect(parseRoomIconMetadata("not json")).toBeNull();
  });

  it("parses geometry room_icon with and without a tint", () => {
    expect(parseRoomIconMetadata({ kind: "geometry", shape: "Orbit" })).toEqual({ kind: "geometry", shape: "orbit" });
    expect(parseRoomIconMetadata('{"kind":"geometry","shape":"hex","color":"#5b74a8"}')).toEqual({
      kind: "geometry",
      shape: "hex",
      color: "#5B74A8",
    });
    expect(parseRoomIconMetadata({ kind: "geometry", shape: "circle" })).toBeNull();
    expect(parseRoomIconMetadata({ kind: "geometry", shape: "hex", color: "teal" })).toBeNull();
    expect(parseRoomIconMetadata({ kind: "geometry" })).toBeNull();
  });

  it("extracts room metadata from FCM remoteMessage.data and APNs trigger.payload", () => {
    const fcmMeta = parsePushMetadata(
      {},
      {
        type: "push",
        remoteMessage: {
          data: {
            room_id: "2",
            room_name: "Production Ops",
            room_icon: '{"kind":"badge","glyph":"🔥","color":"#E0501E"}',
            channel_id: "opensecond_chime",
            thread: "room-2",
            priority: "time_sensitive",
            sound: "chime",
          },
        },
      },
    );
    expect(fcmMeta).toEqual({
      link: null,
      roomId: 2,
      roomName: "Production Ops",
      roomIcon: { kind: "badge", glyph: "🔥", color: "#E0501E" },
      channelId: "opensecond_chime",
      thread: "room-2",
      priority: "time_sensitive",
      sound: "chime",
    });
    expect(roomLinkFromMetadata(fcmMeta)).toBe("opensecond://chat?room=2");

    const apnsMeta = parsePushMetadata(null, {
      type: "push",
      payload: {
        aps: { alert: { title: "Ops", body: "Done" }, "interruption-level": "passive" },
        link: "opensecond://chat?room=5",
        room_id: 5,
        room_name: "Alerts",
        room_icon: { kind: "image", path: "avatars/ops.png" },
      },
    });
    expect(apnsMeta).toMatchObject({
      link: "opensecond://chat?room=5",
      roomId: 5,
      roomName: "Alerts",
      roomIcon: { kind: "image", path: "avatars/ops.png" },
    });
    expect(roomLinkFromMetadata(apnsMeta)).toBe("opensecond://chat?room=5");
  });
});
