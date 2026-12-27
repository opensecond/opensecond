import { describe, expect, it } from "vitest";
import { createMirrorDb, MESSAGES_FTS_TABLE, MIRROR_TABLES } from "@opensecond/client-sync";
import { createNodeSqliteAdapter } from "./index";

describe("createNodeSqliteAdapter", () => {
  it("initializes mirror schema, pragmas, tables, and FTS5", () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const db = createMirrorDb(adapter);

    const fk = adapter.getFirstSync<{ foreign_keys: number }>("PRAGMA foreign_keys");
    expect(Number(fk?.foreign_keys)).toBe(1);
    const syncMode = adapter.getFirstSync<{ synchronous: number }>("PRAGMA synchronous");
    expect(Number(syncMode?.synchronous)).toBe(1);
    const tempStore = adapter.getFirstSync<{ temp_store: number }>("PRAGMA temp_store");
    expect(Number(tempStore?.temp_store)).toBe(2);
    const cacheSize = adapter.getFirstSync<{ cache_size: number }>("PRAGMA cache_size");
    expect(Number(cacheSize?.cache_size)).toBe(-16000);

    expect(db.migration.fts5Enabled).toBe(true);
    expect(db.migration.rebootstrapRequired).toBe(false);

    const tables = adapter
      .getAllSync<{ name: string }>(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'messages_fts%'",
      )
      .map((row) => row.name)
      .sort();
    expect(tables).toEqual([...MIRROR_TABLES].sort());

    const ftsTable = adapter.getFirstSync<{ name: string }>("SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?", [
      MESSAGES_FTS_TABLE,
    ]);
    expect(ftsTable?.name).toBe(MESSAGES_FTS_TABLE);

    adapter.closeSync();
  });

  it("commits, rolls back on error, and handles nested savepoints in sync transactions", () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const db = createMirrorDb(adapter);
    const sid = "machine:sync-tx";

    adapter.withTransactionSync(() => {
      db.upsertSpaces(sid, [{ id: 1, name: "Committed", kind: "personal", personal: true, createdAt: "2026-12-27T10:00:00Z" }]);
    });
    expect(db.listSpaces(sid).map((s) => s.name)).toEqual(["Committed"]);

    expect(() =>
      adapter.withTransactionSync(() => {
        db.upsertSpaces(sid, [{ id: 2, name: "RolledBack", kind: "shared", personal: false, createdAt: "2026-12-27T10:01:00Z" }]);
        throw new Error("boom sync");
      }),
    ).toThrow("boom sync");
    expect(db.listSpaces(sid).map((s) => s.id)).toEqual([1]);

    // Nested savepoint: inner error rolls back only inner writes while outer commits.
    adapter.withTransactionSync(() => {
      db.upsertSpaces(sid, [{ id: 3, name: "Outer", kind: "shared", personal: false, createdAt: "2026-12-27T10:02:00Z" }]);
      expect(() =>
        adapter.withTransactionSync(() => {
          db.upsertSpaces(sid, [{ id: 4, name: "InnerFail", kind: "shared", personal: false, createdAt: "2026-12-27T10:03:00Z" }]);
          throw new Error("inner fail");
        }),
      ).toThrow("inner fail");
      adapter.withTransactionSync(() => {
        db.upsertSpaces(sid, [{ id: 5, name: "InnerOk", kind: "shared", personal: false, createdAt: "2026-12-27T10:04:00Z" }]);
      });
    });

    expect(
      db
        .listSpaces(sid)
        .map((s) => s.id)
        .sort((a, b) => a - b),
    ).toEqual([1, 3, 5]);

    adapter.closeSync();
  });

  it("serializes concurrent async transactions and recovers after rollback", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const db = createMirrorDb(adapter);
    const sid = "machine:async-tx";
    const order: string[] = [];

    const tx1 = adapter.withTransactionAsync!(async (tx) => {
      order.push("tx1:start");
      await tx.runAsync(
        `INSERT INTO spaces (server_id, id, name, kind, is_personal, data_json, updated_at)
         VALUES (?, ?, ?, 'personal', 1, '{}', ?)`,
        [sid, 1, "First", "2026-12-27T10:00:00Z"],
      );
      await Promise.resolve();
      order.push("tx1:end");
    });

    const tx2 = adapter.withTransactionAsync!(async (tx) => {
      order.push("tx2:start");
      await tx.runAsync(
        `INSERT INTO spaces (server_id, id, name, kind, is_personal, data_json, updated_at)
         VALUES (?, ?, ?, 'shared', 0, '{}', ?)`,
        [sid, 2, "ShouldRollback", "2026-12-27T10:01:00Z"],
      );
      throw new Error("boom async");
    });

    const tx3 = adapter.withTransactionAsync!(async (tx) => {
      order.push("tx3:start");
      const row = await tx.getFirstAsync<{ c: number }>("SELECT COUNT(*) AS c FROM spaces WHERE server_id = ?", [sid]);
      expect(Number(row?.c)).toBe(1);
      await tx.runAsync(
        `INSERT INTO spaces (server_id, id, name, kind, is_personal, data_json, updated_at)
         VALUES (?, ?, ?, 'shared', 0, '{}', ?)`,
        [sid, 3, "Third", "2026-12-27T10:02:00Z"],
      );
      const all = await tx.getAllAsync<{ id: number }>("SELECT id FROM spaces WHERE server_id = ? ORDER BY id ASC", [sid]);
      expect(all.map((r) => Number(r.id))).toEqual([1, 3]);
      order.push("tx3:end");
    });

    const results = await Promise.allSettled([tx1, tx2, tx3]);
    expect(results[0]?.status).toBe("fulfilled");
    expect(results[1]?.status).toBe("rejected");
    expect(results[2]?.status).toBe("fulfilled");
    expect(order).toEqual(["tx1:start", "tx1:end", "tx2:start", "tx3:start", "tx3:end"]);

    await db.upsertMessagesAsync(sid, 10, [
      { id: 100, text: "Async message write", mine: true, at: "2026-12-27T10:05:00Z", time: "10:05" },
    ]);
    await db.applySyncEnvelopeAsync(
      sid,
      {
        seq: 42,
        messagesByRoom: {
          "10": [{ id: 101, text: "Envelope async message", mine: false, at: "2026-12-27T10:06:00Z", time: "10:06" }],
        },
      },
      'W/"42"',
    );
    expect(db.listMessages(sid, 10).map((m) => m.id)).toEqual([100, 101]);
    expect(db.getSyncMeta(sid)?.lastSeq).toBe(42);

    adapter.closeSync();
  });

  it("supports FTS5 message search with room filtering and excludes soft-deleted rows", () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const db = createMirrorDb(adapter);
    const sid = "machine:fts";

    db.upsertMessages(sid, 1, [
      { id: 1, text: "Alpha deployment checklist ready", mine: false, at: "2026-12-27T10:00:00Z", time: "10:00" },
      { id: 2, text: "Deleted deployment note", mine: false, at: "2026-12-27T10:01:00Z", time: "10:01" },
    ]);
    db.upsertMessages(sid, 2, [
      { id: 20, text: "Beta deployment approval granted", mine: true, at: "2026-12-27T10:02:00Z", time: "10:02" },
    ]);
    adapter.runSync("UPDATE messages SET deleted_at = '2026-12-27T10:03:00Z' WHERE server_id = ? AND room_id = 1 AND id = 2", [sid]);

    const allHits = db.searchMessages(sid, "deployment");
    expect([...allHits.keys()].sort((a, b) => a - b)).toEqual([1, 2]);
    expect(allHits.get(1)?.messageId).toBe(1);
    expect(allHits.get(2)?.messageId).toBe(20);

    const roomFiltered = db.searchMessages(sid, "deployment", [2]);
    expect([...roomFiltered.keys()]).toEqual([2]);

    const ftsDirect = adapter.getAllSync<{ room_id: number; id: number }>(
      `SELECT m.room_id AS room_id, m.id AS id
       FROM ${MESSAGES_FTS_TABLE} f
       JOIN messages m ON m.rowid = f.rowid
       WHERE m.server_id = ? AND ${MESSAGES_FTS_TABLE} MATCH ?
       ORDER BY m.room_id ASC`,
      [sid, "checklist"],
    );
    expect(ftsDirect.map((row) => ({ room_id: Number(row.room_id), id: Number(row.id) }))).toEqual([{ room_id: 1, id: 1 }]);

    adapter.closeSync();
  });

  it("closes the database handle cleanly", () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    createMirrorDb(adapter);

    adapter.closeSync();
    expect(() => adapter.getFirstSync("SELECT 1")).toThrow();
  });
});
