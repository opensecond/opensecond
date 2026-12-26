import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "@/api/errors";
import { createMirrorDb } from "@/mirror";
import { createNodeSqliteAdapter } from "@/mirror/nodeSqliteAdapter";
import { createOutboxProcessor, generateClientId } from "./outbox";
import type { GroupBriefConflict } from "./types";

describe("outbox processor (real node:sqlite)", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("enqueues optimistic message, clears draft atomically, drains FIFO, and reconciles by (server_id, client_id)", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:outbox";
    mirror.upsertRooms(sid, [
      { id: 5, name: "Chat", active: true, busy: false, needs: 0, project: null, unread: 3, space: 1, kind: "ongoing" },
    ]);
    mirror.upsertDraft(sid, 5, { text: "Hello outbox", quotes: [], attachments: [] });

    const order: string[] = [];
    const reconciled: number[] = [];

    const outbox = createOutboxProcessor({
      mirror,
      canSend: () => false, // queue first, then drain deterministically
      execute: (_s, item) => {
        order.push(`${item.kind}:${item.clientId}`);
        if (item.kind === "send_message") {
          return Promise.resolve({
            serverMessage: {
              id: 500,
              text: "Hello outbox",
              mine: true,
              at: "2026-12-24T10:00:00Z",
              time: "now",
              clientId: item.clientId,
            },
          });
        }
        return Promise.resolve();
      },
      onReconciled: (_s, _room, _cid, msg) => reconciled.push(msg.id),
    });

    const sent = outbox.enqueueSendMessage(sid, {
      roomId: 5,
      text: "Hello outbox",
      files: [],
      quotes: [],
    });

    // Draft cleared atomically, unread zeroed immediately, optimistic temp negative-id message stored, outbox queued.
    expect(mirror.getDraft(sid, 5)).toBeNull();
    expect(mirror.getRoom(sid, 5)?.unreadCount).toBe(0);
    expect(mirror.getRoom(sid, 5)?.data.unread).toBe(0);
    expect(sent.optimisticMessage.id).toBeLessThan(0);
    expect(mirror.listMessages(sid, 5)).toHaveLength(1);
    expect(mirror.listOutbox(sid)).toHaveLength(1);

    // Coalesced seen markers collapse to one entry, preserve highest latestMessageId, and keep unread zeroed.
    outbox.enqueueSeen(sid, 5, 499);
    outbox.enqueueSeen(sid, 5, 500);
    outbox.enqueueSeen(sid, 5, null);
    expect(mirror.getRoom(sid, 5)?.unreadCount).toBe(0);
    expect(mirror.getRoom(sid, 5)?.data.unread).toBe(0);
    const seenItems = mirror.listOutbox(sid).filter((o) => o.kind === "seen");
    expect(seenItems).toHaveLength(1);
    expect(JSON.parse(seenItems[0]!.payloadJson)).toEqual({ roomId: 5, latestMessageId: 500 });

    // Re-enable sending with a fresh processor to drain strictly FIFO.
    outbox.stop();
    const drainer = createOutboxProcessor({
      mirror,
      canSend: () => true,
      execute: (_s, item) => {
        order.push(`${item.kind}:${item.clientId}`);
        if (item.kind === "send_message") {
          return Promise.resolve({
            serverMessage: {
              id: 500,
              text: "Hello outbox",
              mine: true,
              at: "2026-12-24T10:00:00Z",
              time: "now",
              clientId: item.clientId,
            },
          });
        }
        return Promise.resolve();
      },
      onReconciled: (_s, _room, _cid, msg) => reconciled.push(msg.id),
    });

    await drainer.drain(sid);
    expect(order).toEqual([`send_message:${sent.clientId}`, "seen:seen:5"]);
    expect(reconciled).toEqual([500]);
    expect(mirror.listOutbox(sid)).toEqual([]);
    // Temp negative row swapped atomically with authoritative id 500 (zero duplicates).
    expect(mirror.listMessages(sid, 5).map((m) => m.id)).toEqual([500]);
    expect(mirror.listMessages(sid, 5)[0]?.clientId).toBe(sent.clientId);

    // Optimistic negative-id messages sort AFTER positive messages and reconcile on legacy echoes without clientId.
    drainer.stop();
    const second = drainer.enqueueSendMessage(sid, { roomId: 5, text: "Legacy echo", files: [], quotes: [] });
    expect(second.optimisticMessage.id).toBeLessThan(0);
    const pendingList = mirror.listMessages(sid, 5);
    expect(pendingList.map((m) => m.id)).toEqual([500, second.optimisticMessage.id]);
    mirror.upsertMessages(sid, 5, [{ id: 501, text: "Legacy echo", mine: true, at: "2026-12-24T10:01:00Z", time: "now" }]);
    expect(mirror.listMessages(sid, 5).map((m) => m.id)).toEqual([500, 501]);

    // Verify UUIDv7 format.
    expect(generateClientId(1735034400000)).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);

    adapter.closeSync();
  });

  it("retries with exponential backoff on transient failures and marks failed after maxAttempts", async () => {
    vi.useFakeTimers();
    let clock = 1_735_034_400_000;
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:backoff";

    let attempts = 0;
    const outbox = createOutboxProcessor({
      mirror,
      now: () => clock,
      baseBackoffMs: 1_000,
      maxBackoffMs: 4_000,
      maxAttempts: 3,
      execute: () => {
        attempts += 1;
        return Promise.reject(new ApiError(503, "temporarily unavailable"));
      },
    });

    const item = outbox.enqueueMutation(sid, { kind: "apply_settings", payload: { on: true } });
    await outbox.drain(sid);
    expect(attempts).toBe(1);
    expect(mirror.listOutbox(sid)[0]?.status).toBe("pending");
    expect(Date.parse(mirror.listOutbox(sid)[0]!.nextRetryAt!) - clock).toBe(1_000);

    clock += 1_000;
    await outbox.drain(sid);
    expect(attempts).toBe(2);
    expect(Date.parse(mirror.listOutbox(sid)[0]!.nextRetryAt!) - clock).toBe(2_000);

    clock += 2_000;
    await outbox.drain(sid);
    expect(attempts).toBe(3);
    expect(mirror.listOutbox(sid)[0]?.status).toBe("failed");
    expect(mirror.listOutbox(sid)[0]?.clientId).toBe(item.clientId);

    outbox.stop();
    adapter.closeSync();
  });

  it("handles group_brief 409 Conflict by refreshing authoritative metadata and emitting conflict notice without overwriting", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:conflict";
    mirror.upsertRooms(sid, [
      {
        id: 9,
        name: "Roadmap",
        active: true,
        busy: false,
        needs: 0,
        project: null,
        unread: 0,
        space: 1,
        kind: "ongoing",
        groupBrief: "v1",
        groupBriefVersion: 1,
      },
    ]);

    const conflicts: GroupBriefConflict[] = [];
    const outbox = createOutboxProcessor({
      mirror,
      execute: () => Promise.reject(new ApiError(409, "group_brief_version mismatch")),
      refreshRoomOnConflict: (_s, roomId) => {
        mirror.upsertRooms(sid, [
          {
            id: roomId,
            name: "Roadmap",
            active: true,
            busy: false,
            needs: 0,
            project: null,
            unread: 0,
            space: 1,
            kind: "ongoing",
            groupBrief: "Server v2 brief",
            groupBriefVersion: 2,
            groupBriefUpdatedBy: "teammate",
          },
        ]);
        return Promise.resolve({ groupBrief: "Server v2 brief", groupBriefVersion: 2, updatedBy: "teammate" });
      },
      onConflict: (c) => conflicts.push(c),
    });

    outbox.enqueueMutation(sid, {
      kind: "patch_room",
      roomId: 9,
      payload: { roomId: 9, patch: { groupBrief: "Stale local edit" }, expectedGroupBriefVersion: 1 },
    });
    await outbox.drain(sid);

    expect(mirror.listOutbox(sid)).toEqual([]);
    expect(mirror.getRoom(sid, 9)?.groupBrief).toBe("Server v2 brief");
    expect(mirror.getRoom(sid, 9)?.groupBriefVersion).toBe(2);
    expect(conflicts).toHaveLength(1);
    expect(conflicts[0]).toMatchObject({
      roomId: 9,
      localBrief: "Stale local edit",
      serverBrief: "Server v2 brief",
      serverVersion: 2,
      updatedBy: "teammate",
    });

    outbox.stop();
    adapter.closeSync();
  });

  it("pauses without burning attempts while offline and flushes immediately on backoff reset", async () => {
    vi.useFakeTimers();
    let clock = 1_735_034_400_000;
    let deviceOffline = false;
    let serverUp = false;
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:offline-pause";
    const onNetworkFailure = vi.fn();

    let attempts = 0;
    const outbox = createOutboxProcessor({
      mirror,
      now: () => clock,
      baseBackoffMs: 10_000,
      maxBackoffMs: 60_000,
      maxAttempts: 3,
      isDeviceOffline: () => deviceOffline,
      onNetworkFailure,
      execute: () => {
        attempts += 1;
        if (!serverUp) {
          deviceOffline = true;
          return Promise.reject(new ApiError(0, "Can't reach OpenSecond"));
        }
        return Promise.resolve();
      },
    });

    outbox.enqueueMutation(sid, { kind: "apply_settings", payload: { on: true } });
    await outbox.drain(sid);
    expect(onNetworkFailure).toHaveBeenCalledTimes(1);
    expect(attempts).toBe(1);
    expect(mirror.listOutbox(sid)[0]?.status).toBe("pending");
    expect(mirror.listOutbox(sid)[0]?.attempts).toBe(0);

    // While offline, drain is a no-op.
    await outbox.drain(sid);
    expect(attempts).toBe(1);

    // Seed a future nextRetryAt and verify resetBackoff flushes immediately on reconnect.
    mirror.markOutboxRetry(sid, mirror.listOutbox(sid)[0]!.clientId, {
      error: "transient",
      nextRetryAt: new Date(clock + 30_000).toISOString(),
      failed: false,
    });
    deviceOffline = false;
    serverUp = true;
    await outbox.drain(sid, { resetBackoff: true });
    expect(attempts).toBe(2);
    expect(mirror.listOutbox(sid)).toEqual([]);

    outbox.stop();
    adapter.closeSync();
  });

  it("handles report_ops send, alreadyReported drop, 409 review, 404 deleted, update, discard, and offline pause", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:ops-outbox";
    const sentResponses: number[] = [];
    const reviews: { messageId: number; reason: string; message: string }[] = [];
    let offline = true;
    let mode: "ok" | "already" | "mismatch" | "deleted" = "ok";

    const outbox = createOutboxProcessor({
      mirror,
      isDeviceOffline: () => offline,
      canSend: () => !offline,
      onOpsReportSent: (_s, _r, _m, res) => sentResponses.push(res.reportId),
      onOpsReportReview: (_s, messageId, reason, message) => reviews.push({ messageId, reason, message }),
      execute: () => {
        if (mode === "mismatch") {
          return Promise.reject(
            new ApiError(409, "A key was hidden in your note. Not sent yet. Check the note, then send.", {
              code: "preview_mismatch",
              error: "A key was hidden in your note. Not sent yet. Check the note, then send.",
              mismatch: {
                reason: "note_redacted",
                note: "token [secret]",
                digest: "new-digest",
                digestVersion: 1,
                fields: [],
                excerpt: "hi",
                context: [],
                preview: null,
              },
            }),
          );
        }
        if (mode === "deleted") {
          return Promise.reject(new ApiError(404, "Message not found."));
        }
        return Promise.resolve({
          opsReportResponse: {
            ok: true,
            alreadyReported: mode === "already",
            reportId: mode === "already" ? 77 : 42,
            targetRoomId: 20,
            targetRoomName: "ops",
            reportMessageId: 500,
            sourceRoomId: 10,
            sourceMessageId: 99,
            receipt: {
              reportId: mode === "already" ? 77 : 42,
              targetRoomId: 20,
              targetRoomName: "ops",
              reportMessageId: 500,
              reportedAt: "2026-12-24T12:00:00Z",
              status: "open",
            },
            incident: {} as never,
          },
        });
      },
    });

    // Offline enqueue stays pending without sending.
    outbox.enqueueOpsReport(sid, {
      roomId: 10,
      messageId: 99,
      targetRoomName: "ops",
      note: "token raw",
      includeContext: false,
      digestVersion: 1,
      previewDigest: "d1",
      clientReportId: "cid-ops-1",
      clientReportedAt: "2026-12-24T11:55:00Z",
    });
    await outbox.drain(sid);
    expect(mirror.listOutbox(sid)[0]?.status).toBe("pending");

    // Back online with 409 note_redacted -> moves to review and replaces note with redacted text.
    offline = false;
    mode = "mismatch";
    await outbox.drain(sid);
    const inReview = mirror.listOutbox(sid, ["review"])[0];
    expect(inReview?.clientId).toBe("cid-ops-1");
    expect(JSON.parse(inReview!.payloadJson)).toMatchObject({ note: "token [secret]", reviewReason: "note_redacted" });
    expect(reviews).toHaveLength(1);

    // Updating and resending with matching digest succeeds and clears outbox.
    mode = "already";
    outbox.updateOpsReport(sid, "cid-ops-1", {
      roomId: 10,
      messageId: 99,
      targetRoomName: "ops",
      note: "token [secret]",
      includeContext: false,
      digestVersion: 1,
      previewDigest: "new-digest",
      clientReportId: "cid-ops-1",
      clientReportedAt: "2026-12-24T11:55:00Z",
    });
    await outbox.drain(sid);
    expect(mirror.listOutbox(sid)).toEqual([]);
    expect(sentResponses).toEqual([77]);

    // 404 while queued moves to review with message_deleted and discard removes it.
    mode = "deleted";
    outbox.enqueueOpsReport(sid, {
      roomId: 10,
      messageId: 101,
      targetRoomName: "ops",
      includeContext: false,
      digestVersion: 1,
      previewDigest: "d2",
      clientReportId: "cid-ops-2",
      clientReportedAt: "2026-12-24T12:01:00Z",
    });
    await outbox.drain(sid);
    const deletedRow = mirror.listOutbox(sid, ["review"])[0];
    expect(JSON.parse(deletedRow!.payloadJson)).toMatchObject({ reviewReason: "message_deleted" });
    outbox.discardItem(sid, "cid-ops-2");
    expect(mirror.listOutbox(sid)).toEqual([]);

    outbox.stop();
    adapter.closeSync();
  });
});
