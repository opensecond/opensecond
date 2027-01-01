import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "@opensecond/client-api";
import { createNodeSqliteAdapter } from "../test/nodeSqliteAdapter";
import { createMirrorDb } from "./mirrorDb";
import {
  createOutboxProcessor,
  generateClientId,
  type CreateNoteMutationPayload,
  type DecideApprovalMutationPayload,
  type DiarySaveMutationPayload,
  type PinMessageMutationPayload,
} from "./outbox";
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

  it("enqueues, lists, filters, deduplicates, safely parses, and drains all unified mutation kinds FIFO", async () => {
    let clock = 1_735_034_400_000;
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:unified";
    const otherSid = "machine:other";
    mirror.upsertRooms(sid, [
      { id: 12, name: "General", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing" },
    ]);

    let online = false;
    let changedCalls = 0;
    const executed: string[] = [];

    const outbox = createOutboxProcessor({
      mirror,
      canSend: () => online,
      now: () => clock,
      onChanged: (changedServerId) => {
        if (changedServerId === sid) changedCalls += 1;
      },
      execute: (_s, item) => {
        executed.push(`${item.kind}:${item.clientId}`);
        if (item.kind === "send_message") {
          return Promise.resolve({ discardOptimistic: true });
        }
        return Promise.resolve();
      },
    });

    const msg = outbox.enqueueSendMessage(sid, { roomId: 12, text: "Ping", files: [], quotes: [] });
    clock += 10;
    const notePayload: CreateNoteMutationPayload = { text: "Draft note", title: "Idea", createdAt: "2026-12-28T00:00:00Z" };
    const noteId = outbox.enqueueMutation(sid, "create_note", notePayload, { clientId: "note-1" });
    clock += 10;
    const customPayload = { title: "Ship extension mutation", roomId: 12, createdAt: "2026-12-28T00:01:00Z" };
    const customId = outbox.enqueueMutation(sid, "ext:custom:create", customPayload, { clientId: "ext-1", roomId: 12 });
    clock += 10;
    const diaryPayload: DiarySaveMutationPayload = {
      uid: "diary-entry-1",
      text: "Updated diary",
      title: "Morning",
      updatedAt: "2026-12-28T00:02:00Z",
    };
    const diaryId = outbox.enqueueMutation(sid, "diary_save", diaryPayload, { clientId: "diary-1" });
    clock += 10;
    const pinPayload: PinMessageMutationPayload = { roomId: 12, messageId: 88, pinned: true };
    const pinId = outbox.enqueueMutation(sid, "pin_message", pinPayload, { clientId: "pin-1", roomId: 12 });
    clock += 10;
    const approvalPayload: DecideApprovalMutationPayload = { approvalId: 42, decision: "approve", note: "LGTM" };
    const approvalId = outbox.enqueueMutation(sid, "decide_approval", approvalPayload, { clientId: "approval-1" });

    // Idempotent overwrite with same clientId keeps single row and preserves FIFO slot.
    const updatedNotePayload: CreateNoteMutationPayload = { text: "Revised note", title: "Idea v2", createdAt: "2026-12-28T00:00:00Z" };
    const noteIdAgain = outbox.enqueueMutation(sid, "create_note", updatedNotePayload, { clientId: "note-1" });
    expect(noteIdAgain).toBe(noteId);

    // Other server rows remain strictly isolated.
    outbox.enqueueMutation(otherSid, "create_note", { text: "Isolated" }, { clientId: "other-note" });
    expect(changedCalls).toBe(7);

    const all = outbox.listPendingMutations(sid);
    expect(all.map((entry) => `${entry.kind}:${entry.clientId}`)).toEqual([
      `send_message:${msg.clientId}`,
      `create_note:${noteId}`,
      `ext:custom:create:${customId}`,
      `diary_save:${diaryId}`,
      `pin_message:${pinId}`,
      `decide_approval:${approvalId}`,
    ]);
    expect(all[1]).toMatchObject({
      clientId: "note-1",
      serverId: sid,
      kind: "create_note",
      status: "pending",
      attempts: 0,
      nextRetryAt: 0,
      lastError: null,
      payload: updatedNotePayload,
    });
    expect(all[1]!.createdAt).toBe(1_735_034_400_010);
    expect(all[2]!.payload).toEqual(customPayload);
    expect(all[3]!.payload).toEqual(diaryPayload);
    expect(all[4]!.payload).toEqual(pinPayload);
    expect(all[5]!.payload).toEqual(approvalPayload);

    // Kind filtering (single, multi, empty).
    expect(outbox.listPendingMutations(sid, ["pin_message"]).map((e) => e.clientId)).toEqual(["pin-1"]);
    expect(outbox.listPendingMutations(sid, ["ext:custom:create", "decide_approval"]).map((e) => e.clientId)).toEqual([
      "ext-1",
      "approval-1",
    ]);
    expect(outbox.listPendingMutations(sid, [])).toEqual([]);

    // Malformed payload_json safely parses to null without throwing.
    adapter.runSync("UPDATE outbox SET payload_json = ? WHERE server_id = ? AND client_id = ?", ["{bad-json", sid, "pin-1"]);
    expect(outbox.listPendingMutations(sid, ["pin_message"])[0]?.payload).toBeNull();

    // Auto-flush triggers when online and drains FIFO across all 6 kinds.
    online = true;
    const autoFlushId = outbox.enqueueMutation(sid, "create_note", { text: "Triggers flush" }, { clientId: "note-auto" });
    await outbox.drain(sid);
    expect(executed).toEqual([
      `send_message:${msg.clientId}`,
      "create_note:note-1",
      "ext:custom:create:ext-1",
      "diary_save:diary-1",
      "pin_message:pin-1",
      "decide_approval:approval-1",
      `create_note:${autoFlushId}`,
    ]);
    expect(outbox.listPendingMutations(sid)).toEqual([]);
    expect(outbox.countPendingMutations(sid)).toBe(0);
    expect(outbox.countPendingMutations(otherSid)).toBe(1);

    outbox.stop();
    adapter.closeSync();
  });

  it("counts pending and sending rows while excluding failed and review, and removes mutations cleanly", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:counts-remove";
    mirror.upsertRooms(sid, [
      { id: 3, name: "Chat", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing" },
    ]);

    let online = false;
    let changedCalls = 0;
    const outbox = createOutboxProcessor({
      mirror,
      canSend: () => online,
      onChanged: () => {
        changedCalls += 1;
      },
      execute: (_s, item) => {
        if (item.clientId === "fail-note") {
          return Promise.reject(new ApiError(400, "invalid note"));
        }
        if (item.clientId === "review-ops") {
          return Promise.reject(new ApiError(404, "deleted"));
        }
        return Promise.resolve();
      },
    });

    outbox.enqueueMutation(sid, "create_note", { text: "Bad" }, { clientId: "fail-note" });
    outbox.enqueueOpsReport(sid, {
      roomId: 3,
      messageId: 77,
      includeContext: false,
      digestVersion: 1,
      previewDigest: "d-review",
      clientReportId: "review-ops",
      clientReportedAt: "2026-12-28T00:00:00Z",
    });

    online = true;
    await outbox.drain(sid);

    online = false;
    outbox.enqueueMutation(sid, "ext:custom:create", { title: "Pending item" }, { clientId: "pending-ext" });
    outbox.enqueueMutation(sid, "diary_save", { uid: "d1", text: "In flight" }, { clientId: "sending-diary" });
    mirror.markOutboxSending(sid, "sending-diary");
    const sent = outbox.enqueueSendMessage(sid, { roomId: 3, text: "Optimistic", files: [], quotes: [] });

    // countPendingMutations matches Mobile syncQueue.ts semantics: counts pending + sending, excludes failed & review.
    expect(outbox.countPendingMutations(sid)).toBe(3);
    expect(outbox.countPendingMutations(sid, ["create_note"])).toBe(0);
    expect(outbox.countPendingMutations(sid, ["ext:custom:create", "diary_save"])).toBe(2);
    expect(outbox.countPendingMutations(sid, ["report_ops"])).toBe(0);
    expect(outbox.countPendingMutations(sid, [])).toBe(0);

    // listPendingMutations still returns failed and review entries for inspection/retry.
    expect(outbox.listPendingMutations(sid).map((e) => `${e.clientId}:${e.status}`)).toEqual([
      "fail-note:failed",
      "review-ops:review",
      "pending-ext:pending",
      "sending-diary:sending",
      `${sent.clientId}:pending`,
    ]);

    const callsBeforeRemove = changedCalls;
    expect(outbox.removeMutation(sid, "does-not-exist")).toBe(false);
    expect(changedCalls).toBe(callsBeforeRemove);

    expect(outbox.removeMutation(sid, "pending-ext")).toBe(true);
    expect(changedCalls).toBe(callsBeforeRemove + 1);
    expect(outbox.countPendingMutations(sid)).toBe(2);

    // Removing a send_message also discards its optimistic negative-id message row.
    expect(mirror.listOptimisticMessages(sid)).toHaveLength(1);
    expect(outbox.removeMutation(sid, sent.clientId)).toBe(true);
    expect(mirror.listOptimisticMessages(sid)).toEqual([]);
    expect(outbox.countPendingMutations(sid)).toBe(1);

    outbox.stop();
    adapter.closeSync();
  });

  it("retries failed mutations with optional kind filtering and flushes FIFO", async () => {
    let clock = 1_735_034_400_000;
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:retry-failed";

    let online = false;
    let shouldFail = true;
    let changedCalls = 0;
    const flushed: string[] = [];

    const outbox = createOutboxProcessor({
      mirror,
      canSend: () => online,
      now: () => clock,
      onChanged: () => {
        changedCalls += 1;
      },
      execute: (_s, item) => {
        if (shouldFail) {
          return Promise.reject(new ApiError(400, `rejected ${item.clientId}`));
        }
        flushed.push(`${item.kind}:${item.clientId}`);
        return Promise.resolve();
      },
    });

    outbox.enqueueMutation(sid, "create_note", { text: "Note 1" }, { clientId: "n1" });
    clock += 10;
    outbox.enqueueMutation(sid, "ext:custom:create", { title: "Ext 1" }, { clientId: "e1" });
    clock += 10;
    outbox.enqueueMutation(sid, "decide_approval", { approvalId: "ap-1", decision: "deny" }, { clientId: "a1" });

    online = true;
    await outbox.drain(sid);

    expect(outbox.countPendingMutations(sid)).toBe(0);
    expect(outbox.listPendingMutations(sid).map((e) => `${e.clientId}:${e.status}:${e.attempts}`)).toEqual([
      "n1:failed:1",
      "e1:failed:1",
      "a1:failed:1",
    ]);
    expect(outbox.listPendingMutations(sid)[0]?.lastError).toBe("rejected n1");

    // No-op when no failed rows match filter.
    const callsBeforeNoop = changedCalls;
    await outbox.retryFailedMutations(sid, ["pin_message"]);
    expect(changedCalls).toBe(callsBeforeNoop);

    // Offline filtered retry resets only matching failed entries.
    online = false;
    shouldFail = false;
    await outbox.retryFailedMutations(sid, ["create_note", "decide_approval"]);
    expect(changedCalls).toBe(callsBeforeNoop + 1);
    expect(outbox.listPendingMutations(sid)).toMatchObject([
      { clientId: "n1", status: "pending", attempts: 0, nextRetryAt: 0, lastError: null },
      { clientId: "e1", status: "failed", attempts: 1, lastError: "rejected e1" },
      { clientId: "a1", status: "pending", attempts: 0, nextRetryAt: 0, lastError: null },
    ]);

    // Online retryAll resets the remaining failed item and flushes everything FIFO.
    online = true;
    await outbox.retryFailedMutations(sid);
    expect(flushed).toEqual(["create_note:n1", "ext:custom:create:e1", "decide_approval:a1"]);
    expect(outbox.listPendingMutations(sid)).toEqual([]);
    expect(outbox.countPendingMutations(sid)).toBe(0);

    outbox.stop();
    adapter.closeSync();
  });

  it("classifies retryable and permanent HTTP statuses matching syncQueue semantics", async () => {
    vi.useFakeTimers();
    const cases: { status: number; retryable: boolean }[] = [
      { status: 0, retryable: true },
      { status: 404, retryable: true },
      { status: 408, retryable: true },
      { status: 429, retryable: true },
      { status: 500, retryable: true },
      { status: 503, retryable: true },
      { status: 400, retryable: false },
      { status: 422, retryable: false },
    ];

    for (const { status, retryable } of cases) {
      const clock = 1_735_034_400_000;
      const adapter = createNodeSqliteAdapter(":memory:");
      const mirror = createMirrorDb(adapter);
      const sid = `machine:status-${status}`;
      const outbox = createOutboxProcessor({
        mirror,
        now: () => clock,
        baseBackoffMs: 1_000,
        maxAttempts: 3,
        execute: () => Promise.reject(new ApiError(status, `http ${status}`)),
      });

      outbox.enqueueMutation(sid, "create_note", { text: `case ${status}` }, { clientId: "c1" });
      await outbox.drain(sid);

      const entry = outbox.listPendingMutations(sid)[0]!;
      expect(entry.attempts, `status ${status}`).toBe(1);
      if (retryable) {
        expect(entry.status, `status ${status}`).toBe("pending");
        expect(entry.nextRetryAt, `status ${status}`).toBe(clock + 1_000);
      } else {
        expect(entry.status, `status ${status}`).toBe("failed");
        expect(entry.nextRetryAt, `status ${status}`).toBe(0);
      }

      outbox.stop();
      adapter.closeSync();
    }
  });

  it("persists queued mutations across SQLite close and reopen and recovers sending rows FIFO", async () => {
    const dir = mkdtempSync(join(tmpdir(), "client-sync-outbox-"));
    const dbPath = join(dir, "mirror.sqlite");
    const sid = "machine:restart";
    let clock = 1_735_034_400_000;

    try {
      const adapter1 = createNodeSqliteAdapter(dbPath);
      const mirror1 = createMirrorDb(adapter1);
      mirror1.upsertRooms(sid, [
        { id: 21, name: "Ops", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing" },
      ]);
      const outbox1 = createOutboxProcessor({
        mirror: mirror1,
        canSend: () => false,
        now: () => clock,
        execute: () => Promise.resolve(),
      });

      const msg = outbox1.enqueueSendMessage(sid, { roomId: 21, text: "Before restart", files: [], quotes: [] });
      clock += 10;
      outbox1.enqueueMutation(sid, "create_note", { text: "Persisted note" }, { clientId: "note-r" });
      clock += 10;
      outbox1.enqueueMutation(sid, "ext:custom:create", { title: "Persisted ext", roomId: 21 }, { clientId: "ext-r", roomId: 21 });
      clock += 10;
      outbox1.enqueueMutation(sid, "diary_save", { uid: "u1", text: "Persisted diary" }, { clientId: "diary-r" });
      clock += 10;
      outbox1.enqueueMutation(sid, "pin_message", { roomId: 21, messageId: 11, pinned: false }, { clientId: "pin-r", roomId: 21 });
      clock += 10;
      outbox1.enqueueMutation(sid, "decide_approval", { approvalId: 99, decision: "approve" }, { clientId: "approval-r" });
      // Simulate a crash while the note mutation was in flight.
      mirror1.markOutboxSending(sid, "note-r");

      outbox1.stop();
      adapter1.closeSync();

      const adapter2 = createNodeSqliteAdapter(dbPath);
      const mirror2 = createMirrorDb(adapter2);
      const drained: string[] = [];
      const outbox2 = createOutboxProcessor({
        mirror: mirror2,
        execute: (_s, item) => {
          drained.push(`${item.kind}:${item.clientId}`);
          if (item.kind === "send_message") {
            return Promise.resolve({ discardOptimistic: true });
          }
          return Promise.resolve();
        },
      });

      expect(outbox2.countPendingMutations(sid)).toBe(6);
      expect(outbox2.listPendingMutations(sid).map((e) => `${e.kind}:${e.clientId}:${e.status}`)).toEqual([
        `send_message:${msg.clientId}:pending`,
        "create_note:note-r:sending",
        "ext:custom:create:ext-r:pending",
        "diary_save:diary-r:pending",
        "pin_message:pin-r:pending",
        "decide_approval:approval-r:pending",
      ]);

      await outbox2.drain(sid);
      expect(drained).toEqual([
        `send_message:${msg.clientId}`,
        "create_note:note-r",
        "ext:custom:create:ext-r",
        "diary_save:diary-r",
        "pin_message:pin-r",
        "decide_approval:approval-r",
      ]);
      expect(outbox2.listPendingMutations(sid)).toEqual([]);
      expect(outbox2.countPendingMutations(sid)).toBe(0);

      outbox2.stop();
      adapter2.closeSync();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
