import { DatabaseSync, type SQLInputValue } from "node:sqlite";
import type { RunResult, SqliteAdapter, SqlParam, SqlRow } from "./sqlite";

function toNodeParams(params: readonly SqlParam[] | undefined): SQLInputValue[] {
  if (!params || params.length === 0) return [];
  return params.map((value) => value);
}

function normalizeRow<T extends SqlRow>(row: unknown): T {
  return { ...(row as SqlRow) } as T;
}

/**
 * Real SQLite adapter powered by Node 22's built-in `node:sqlite` (`DatabaseSync`) for Vitest.
 * Exercises identical DDL, transactions, savepoints, CHECK constraints, and indexes against real SQLite.
 */
export function createNodeSqliteAdapter(filename = ":memory:"): SqliteAdapter {
  const db = new DatabaseSync(filename);
  let txDepth = 0;

  return {
    execSync(sql: string): void {
      db.exec(sql);
    },

    runSync(sql: string, params?: readonly SqlParam[]): RunResult {
      const stmt = db.prepare(sql);
      const result = stmt.run(...toNodeParams(params));
      return {
        changes: Number(result.changes),
        lastInsertRowid: Number(result.lastInsertRowid),
      };
    },

    getFirstSync<T extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]): T | null {
      const stmt = db.prepare(sql);
      const row = stmt.get(...toNodeParams(params));
      return row === undefined ? null : normalizeRow<T>(row);
    },

    getAllSync<T extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]): T[] {
      const stmt = db.prepare(sql);
      return stmt.all(...toNodeParams(params)).map((row) => normalizeRow<T>(row));
    },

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

    closeSync(): void {
      db.close();
    },
  };
}
