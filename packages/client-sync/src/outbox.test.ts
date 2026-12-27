import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "@opensecond/client-api";
import { createNodeSqliteAdapter } from "../test/nodeSqliteAdapter";
import { createMirrorDb } from "./mirrorDb";
import { createOutboxProcessor, generateClientId } from "./outbox";
import type { GroupBriefConflict } from "./syncTypes";

describe("outbox processor", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("generates deterministic UUIDv7 values with custom timestamp and randomBytes", () => {
    const nowMs = 1_735_034_400_000;
    const tsHex = nowMs.toString(16).padStart(12, "0");
    const id = generateClientId(nowMs, () => new Uint8Array(16).fill(0xff));
    expect(id).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
    expect(id).toBe(`${tsHex.slice(0, 8)}-${tsHex.slice(8, 12)}-7fff-bfff-ffffffffffff`);
  });

  it("enqueues optimistic messages, drains FIFO, reconciles and discards, and coalesces seen markers", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:outbox";
    mirror.upsertRooms(sid, [
      { id: 5, name: "Chat", active: true, busy: false, needs: 0, project: null, unread: 3, space: 1, kind: "ongoing" },
    ]);
    mirror.upsertDraft(sid, 5, { text: "Hello outbox", quotes: [], attachments: [] });

    const order: string[] = [];
    const settled: string[] = [];
    const outbox = createOutboxProcessor({
      mirror,
      canSend: () => false,
      execute: () => Promise.resolve(),
    });

    const first = outbox.enqueueSendMessage(sid, { roomId: 5, text: "Hello outbox", files: [], quotes: [] });
    expect(mirror.getDraft(sid, 5)).toBeNull();
    expect(mirror.getRoom(sid, 5)?.unreadCount).toBe(0);
    expect(first.optimisticMessage.id).toBeLessThan(0);

    outbox.enqueueSeen(sid, 5, 499);
    outbox.enqueueSeen(sid, 5, 500);
    outbox.enqueueSeen(sid, 5, null);
    const seenItems = mirror.listOutbox(sid).filter((o) => o.kind === "seen");
    expect(seenItems).toHaveLength(1);
    expect(JSON.parse(seenItems[0]!.payloadJson)).toEqual({ roomId: 5, latestMessageId: 500 });

    const second = outbox.enqueueSendMessage(sid, { roomId: 5, text: "Discard me", files: [], quotes: [] });
    outbox.stop();

    const drainer = createOutboxProcessor({
      mirror,
      execute: (_s, item) => {
        order.push(`${item.kind}:${item.clientId}`);
        if (item.clientId === first.clientId) {
          return Promise.resolve({
            serverMessage: { id: 500, text: "Hello outbox", mine: true, at: "2026-12-27T10:00:00Z", time: "now", clientId: item.clientId },
          });
        }
        if (item.clientId === second.clientId) {
          return Promise.resolve({ discardOptimistic: true });
        }
        return Promise.resolve();
      },
      onSendSettled: (_s, _room, clientId, outcome) => settled.push(`${clientId}:${outcome}`),
    });

    await drainer.drain(sid);
    expect(order).toEqual([`send_message:${first.clientId}`, "seen:seen:5", `send_message:${second.clientId}`]);
    expect(settled).toEqual([`${first.clientId}:reconciled`, `${second.clientId}:discarded`]);
    expect(mirror.listOutbox(sid)).toEqual([]);
    expect(mirror.listMessages(sid, 5).map((m) => m.id)).toEqual([500]);

    drainer.stop();
    adapter.closeSync();
  });

  it("retries with exponential backoff, pauses on 401 and paused client ids, and marks failed at maxAttempts", async () => {
    vi.useFakeTimers();
    let clock = 1_735_034_400_000;
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:backoff";

    let canSend = true;
    let mode: "401" | "503" = "401";
    let attempts = 0;
    const outbox = createOutboxProcessor({
      mirror,
      canSend: () => canSend,
      now: () => clock,
      baseBackoffMs: 1_000,
      maxBackoffMs: 4_000,
      maxAttempts: 2,
      execute: () => {
        attempts += 1;
        return Promise.reject(mode === "401" ? new ApiError(401, "unauthorized") : new ApiError(503, "down"));
      },
    });

    const item = outbox.enqueueMutation(sid, { kind: "apply_settings", payload: { on: true } });
    await outbox.drain(sid);
    expect(attempts).toBe(1);
    expect(mirror.listOutbox(sid)[0]?.status).toBe("pending");
    expect(mirror.listOutbox(sid)[0]?.attempts).toBe(0);

    outbox.setOutboxItemPaused(item.clientId, true);
    await outbox.drain(sid);
    expect(attempts).toBe(1);
    outbox.setOutboxItemPaused(item.clientId, false);

    mode = "503";
    await outbox.drain(sid);
    expect(attempts).toBe(2);
    expect(Date.parse(mirror.listOutbox(sid)[0]!.nextRetryAt!) - clock).toBe(1_000);

    clock += 1_000;
    await outbox.drain(sid);
    expect(attempts).toBe(3);
    expect(mirror.listOutbox(sid)[0]?.status).toBe("failed");

    canSend = false;
    outbox.retryItem(sid, item.clientId);
    expect(mirror.listOutbox(sid)[0]?.status).toBe("pending");
    expect(mirror.listOutbox(sid)[0]?.nextRetryAt).toBeNull();
    outbox.discardItem(sid, item.clientId);
    expect(mirror.listOutbox(sid)).toEqual([]);

    outbox.stop();
    adapter.closeSync();
  });

  it("handles group_brief 409 conflicts and ops report 409/404 review transitions", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:conflicts";
    const conflicts: GroupBriefConflict[] = [];
    const reviews: string[] = [];

    const outbox = createOutboxProcessor({
      mirror,
      refreshRoomOnConflict: () => Promise.resolve({ groupBrief: "Server v2", groupBriefVersion: 2, updatedBy: "teammate" }),
      onConflict: (c) => conflicts.push(c),
      onOpsReportReview: (_s, _m, reason) => reviews.push(reason),
      execute: (_s, item) => {
        if (item.kind === "patch_room") {
          return Promise.reject(new ApiError(409, "conflict"));
        }
        if (item.clientId === "ops-409") {
          return Promise.reject(
            new ApiError(409, "changed", {
              code: "preview_mismatch",
              error: "Redacted note",
              mismatch: { reason: "note_redacted", note: "safe" },
            }),
          );
        }
        return Promise.reject(new ApiError(404, "missing"));
      },
    });

    outbox.enqueueMutation(sid, {
      kind: "patch_room",
      roomId: 9,
      payload: { roomId: 9, patch: { groupBrief: "Local v1" }, expectedGroupBriefVersion: 1 },
    });
    outbox.enqueueOpsReport(sid, {
      roomId: 10,
      messageId: 99,
      note: "secret",
      includeContext: false,
      digestVersion: 1,
      previewDigest: "d1",
      clientReportId: "ops-409",
      clientReportedAt: "2026-12-27T10:00:00Z",
    });
    outbox.enqueueOpsReport(sid, {
      roomId: 10,
      messageId: 100,
      includeContext: false,
      digestVersion: 1,
      previewDigest: "d2",
      clientReportId: "ops-404",
      clientReportedAt: "2026-12-27T10:01:00Z",
    });

    await outbox.drain(sid);
    expect(conflicts).toHaveLength(1);
    expect(conflicts[0]).toMatchObject({ roomId: 9, localBrief: "Local v1", serverBrief: "Server v2", serverVersion: 2 });
    expect(reviews).toEqual(["note_redacted", "message_deleted"]);
    expect(mirror.listOutbox(sid, ["review"]).map((o) => o.clientId)).toEqual(["ops-409", "ops-404"]);

    outbox.stop();
    adapter.closeSync();
  });
});
