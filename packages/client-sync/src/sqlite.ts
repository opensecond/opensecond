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
 * Asynchronous transaction handle used for micro-batched background writes so large delta
 * catch-ups and idle prefetches do not block the UI thread during scroll.
 */
export interface SqliteAsyncTransaction {
  execAsync(sql: string): Promise<void>;
  runAsync(sql: string, params?: readonly SqlParam[]): Promise<RunResult>;
  getFirstAsync<T extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]): Promise<T | null>;
  getAllAsync<T extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]): Promise<T[]>;
}

/**
 * Minimal synchronous (plus optional async transaction) SQLite driver contract shared by
 * native `expo-sqlite` adapters and Node `node:sqlite` test adapters.
 */
export interface SqliteAdapter {
  execSync(sql: string): void;
  runSync(sql: string, params?: readonly SqlParam[]): RunResult;
  getFirstSync<T extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]): T | null;
  getAllSync<T extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]): T[];
  withTransactionSync<T>(fn: () => T): T;
  withTransactionAsync?<T>(fn: (tx: SqliteAsyncTransaction) => Promise<T>): Promise<T>;
  closeSync(): void;
}
