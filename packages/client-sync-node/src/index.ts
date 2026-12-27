import { DatabaseSync, type SQLInputValue } from "node:sqlite";
import type { RunResult, SqliteAdapter, SqliteAsyncTransaction, SqlParam, SqlRow } from "@opensecond/client-sync";

function toNodeParams(params: readonly SqlParam[] | undefined): SQLInputValue[] {
  if (!params || params.length === 0) return [];
  return params.map((value) => value);
}

function normalizeRow<T extends SqlRow>(row: unknown): T {
  return { ...(row as SqlRow) } as T;
}

/**
 * Real SQLite adapter powered by Node 22's built-in `node:sqlite` (`DatabaseSync`) for Vitest.
 * Exercises identical DDL, transactions, savepoints, CHECK constraints, FTS5, and async chunked writes.
 */
export function createNodeSqliteAdapter(filename = ":memory:"): SqliteAdapter {
  const db = new DatabaseSync(filename);
  let txDepth = 0;
  let asyncTxQueue: Promise<void> = Promise.resolve();

  function runSync(sql: string, params?: readonly SqlParam[]): RunResult {
    const stmt = db.prepare(sql);
    const result = stmt.run(...toNodeParams(params));
    return {
      changes: Number(result.changes),
      lastInsertRowid: Number(result.lastInsertRowid),
    };
  }

  function getFirstSync<T extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]): T | null {
    const stmt = db.prepare(sql);
    const row = stmt.get(...toNodeParams(params));
    return row === undefined ? null : normalizeRow<T>(row);
  }

  function getAllSync<T extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]): T[] {
    const stmt = db.prepare(sql);
    return stmt.all(...toNodeParams(params)).map((row) => normalizeRow<T>(row));
  }

  const txHandle: SqliteAsyncTransaction = {
    execAsync: (sql) => {
      db.exec(sql);
      return Promise.resolve();
    },
    runAsync: (sql, params) => Promise.resolve(runSync(sql, params)),
    getFirstAsync: <T extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]) => Promise.resolve(getFirstSync<T>(sql, params)),
    getAllAsync: <T extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]) => Promise.resolve(getAllSync<T>(sql, params)),
  };

  return {
    execSync(sql: string): void {
      db.exec(sql);
    },

    runSync,
    getFirstSync,
    getAllSync,

    withTransactionSync<T>(fn: () => T): T {
      if (txDepth > 0) {
        const savepoint = `mirror_sp_${txDepth}`;
        txDepth += 1;
        db.exec(`SAVEPOINT ${savepoint}`);
        try {
          const result = fn();
          db.exec(`RELEASE SAVEPOINT ${savepoint}`);
          return result;
        } catch (error) {
          try {
            db.exec(`ROLLBACK TO SAVEPOINT ${savepoint}`);
            db.exec(`RELEASE SAVEPOINT ${savepoint}`);
          } catch {
            // Preserve the original failure from fn().
          }
          throw error;
        } finally {
          txDepth -= 1;
        }
      }

      txDepth = 1;
      db.exec("BEGIN IMMEDIATE");
      try {
        const result = fn();
        db.exec("COMMIT");
        return result;
      } catch (error) {
        try {
          db.exec("ROLLBACK");
        } catch {
          // Preserve the original failure from fn().
        }
        throw error;
      } finally {
        txDepth = 0;
      }
    },

    withTransactionAsync<T>(fn: (tx: SqliteAsyncTransaction) => Promise<T>): Promise<T> {
      const run = async (): Promise<T> => {
        db.exec("BEGIN IMMEDIATE");
        try {
          const result = await fn(txHandle);
          db.exec("COMMIT");
          return result;
        } catch (error) {
          try {
            db.exec("ROLLBACK");
          } catch {
            // Preserve the original failure from fn().
          }
          throw error;
        }
      };
      const next = asyncTxQueue.then(run, run);
      asyncTxQueue = next.then(
        () => undefined,
        () => undefined,
      );
      return next;
    },

    closeSync(): void {
      db.close();
    },
  };
}
