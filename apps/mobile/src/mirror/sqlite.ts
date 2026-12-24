/** Bound SQLite parameter values supported identically across expo-sqlite and node:sqlite. */
export type SqlParam = string | number | bigint | Uint8Array | null;

/** A row returned from a SQLite query. */
export type SqlRow = Record<string, unknown>;

/** Result metadata returned from a mutating SQLite statement. */
export interface RunResult {
  changes: number;
  lastInsertRowid: number;
}

/**
 * Minimal synchronous SQLite driver contract shared by the native `expo-sqlite` adapter
 * and the Node 22 `node:sqlite` test adapter.
 */
export interface SqliteAdapter {
  execSync(sql: string): void;
  runSync(sql: string, params?: readonly SqlParam[]): RunResult;
  getFirstSync<T extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]): T | null;
  getAllSync<T extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]): T[];
  withTransactionSync<T>(fn: () => T): T;
  closeSync(): void;
}
