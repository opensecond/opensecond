import type { SqliteAdapter } from "../sqlite";

/** Default message rows written per micro-batched async transaction. */
export const DEFAULT_BULK_WRITE_CHUNK_SIZE = 40;

export interface MirrorStoreContext {
  adapter: SqliteAdapter;
  targetVersion: number;
  now: () => string;
  fts5Enabled: boolean;
  defaultChunkSize: number;
  yieldTurn: () => Promise<void>;
  notifyMessagesChanged: (serverId: string) => void;
  runBatch: <T>(fn: () => T) => T;
}

export function defaultYieldTurn(): Promise<void> {
  return new Promise((resolve) => {
    setTimeout(resolve, 0);
  });
}
