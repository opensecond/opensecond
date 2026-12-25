import { openDatabaseSync, type SQLiteBindValue, type SQLiteDatabase } from "expo-sqlite";
import type { RunResult, SqliteAdapter, SqliteAsyncTransaction, SqlParam, SqlRow } from "./sqlite";

/** Default on-device filename for the normalized local-first SQLite mirror. */
export const DEFAULT_MIRROR_DB_NAME = "opensecond-mirror.db";

function toExpoParams(params: readonly SqlParam[] | undefined): SQLiteBindValue[] {
  if (!params || params.length === 0) return [];
  return params.map((value) => {
    if (typeof value === "bigint") {
      return Number(value);
    }
    return value;
  });
}

/**
 * Native Expo SQLite adapter wrapping `expo-sqlite`'s synchronous API for frame-0 paint and
 * serialized `withExclusiveTransactionAsync` for non-blocking background bulk writes.
 * Imported only from `src/services.ts` so Node/Vitest never loads native Expo modules.
 */
export function createExpoSqliteAdapter(dbName: string = DEFAULT_MIRROR_DB_NAME): SqliteAdapter {
  const db: SQLiteDatabase = openDatabaseSync(dbName);
  let txDepth = 0;
  let asyncTxQueue: Promise<void> = Promise.resolve();

  return {
    execSync(sql: string): void {
      db.execSync(sql);
    },

    runSync(sql: string, params?: readonly SqlParam[]): RunResult {
      const bound = toExpoParams(params);
      const result = bound.length > 0 ? db.runSync(sql, bound) : db.runSync(sql);
      return {
        changes: Number(result.changes),
        lastInsertRowid: Number(result.lastInsertRowId),
      };
    },

    getFirstSync<T extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]): T | null {
      const bound = toExpoParams(params);
      const row = bound.length > 0 ? db.getFirstSync<T>(sql, bound) : db.getFirstSync<T>(sql);
      return row ?? null;
    },

    getAllSync<T extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]): T[] {
      const bound = toExpoParams(params);
      return bound.length > 0 ? db.getAllSync<T>(sql, bound) : db.getAllSync<T>(sql);
    },

    withTransactionSync<T>(fn: () => T): T {
      if (txDepth > 0) {
        const savepoint = `mirror_sp_${txDepth}`;
        txDepth += 1;
        db.execSync(`SAVEPOINT ${savepoint}`);
        try {
          const result = fn();
          db.execSync(`RELEASE SAVEPOINT ${savepoint}`);
          return result;
        } catch (error) {
          try {
            db.execSync(`ROLLBACK TO SAVEPOINT ${savepoint}`);
            db.execSync(`RELEASE SAVEPOINT ${savepoint}`);
          } catch {
            // Preserve the original failure from fn().
          }
          throw error;
        } finally {
          txDepth -= 1;
        }
      }

      txDepth = 1;
      let outcome!: T;
      try {
        db.withTransactionSync(() => {
          outcome = fn();
        });
        return outcome;
      } finally {
        txDepth = 0;
      }
    },

    withTransactionAsync<T>(fn: (tx: SqliteAsyncTransaction) => Promise<T>): Promise<T> {
      const run = async (): Promise<T> => {
        let outcome!: T;
        await db.withExclusiveTransactionAsync(async (txn) => {
          const txHandle: SqliteAsyncTransaction = {
            execAsync: (sql) => txn.execAsync(sql),
            async runAsync(sql, params) {
              const bound = toExpoParams(params);
              const result = bound.length > 0 ? await txn.runAsync(sql, bound) : await txn.runAsync(sql);
              return {
                changes: Number(result.changes),
                lastInsertRowid: Number(result.lastInsertRowId),
              };
            },
            async getFirstAsync<TRow extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]) {
              const bound = toExpoParams(params);
              const row = bound.length > 0 ? await txn.getFirstAsync<TRow>(sql, bound) : await txn.getFirstAsync<TRow>(sql);
              return row ?? null;
            },
            getAllAsync<TRow extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]) {
              const bound = toExpoParams(params);
              return bound.length > 0 ? txn.getAllAsync<TRow>(sql, bound) : txn.getAllAsync<TRow>(sql);
            },
          };
          outcome = await fn(txHandle);
        });
        return outcome;
      };
      const next = asyncTxQueue.then(run, run);
      asyncTxQueue = next.then(
        () => undefined,
        () => undefined,
      );
      return next;
    },

    closeSync(): void {
      db.closeSync();
    },
  };
}
