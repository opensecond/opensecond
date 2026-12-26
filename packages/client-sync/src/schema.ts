import type { SqliteAdapter } from "./sqlite";

/** Current local SQLite mirror schema version tracked in `sync_meta.schema_version`. */
export const MIRROR_SCHEMA_VERSION = 2;

/** External-content FTS5 virtual table mirroring `messages.body_text` for fast offline search. */
export const MESSAGES_FTS_TABLE = "messages_fts";

/** All 16 normalized base tables defined by the local-first mirror schema. */
export const MIRROR_TABLES = [
  "sync_meta",
  "spaces",
  "rooms",
  "agents",
  "room_members",
  "messages",
  "threads",
  "work_item_assignments",
  "work_item_checks",
  "work_item_evidence",
  "work_item_relations",
  "work_item_events",
  "entities_cache",
  "drafts",
  "outbox",
  "media_cache",
] as const;

export type MirrorTableName = (typeof MIRROR_TABLES)[number];

/** Server-synced tables dropped and rebuilt on incompatible schema upgrades or `reset: true`. */
export const SERVER_SYNCED_TABLES = [
  "spaces",
  "rooms",
  "agents",
  "room_members",
  "messages",
  "threads",
  "work_item_assignments",
  "work_item_checks",
  "work_item_evidence",
  "work_item_relations",
  "work_item_events",
  "entities_cache",
] as const;

export type ServerSyncedTableName = (typeof SERVER_SYNCED_TABLES)[number];

/** Connection and performance tuning pragmas applied whenever the mirror database opens. */
export const MIRROR_PRAGMAS = `
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;
PRAGMA temp_store = MEMORY;
PRAGMA cache_size = -16000;
PRAGMA mmap_size = 67108864;
`;

const SYNC_META_DDL = `
CREATE TABLE IF NOT EXISTS sync_meta (
  server_id           TEXT PRIMARY KEY,
  last_seq            INTEGER NOT NULL DEFAULT 0,
  bootstrap_at        TEXT,
  schema_version      INTEGER NOT NULL,
  server_schema_epoch TEXT,
  etag                TEXT,
  updated_at          TEXT NOT NULL
);`;

const SPACES_DDL = `
CREATE TABLE IF NOT EXISTS spaces (
  server_id   TEXT NOT NULL,
  id          INTEGER NOT NULL,
  name        TEXT NOT NULL,
  kind        TEXT NOT NULL,
  icon        TEXT,
  is_personal INTEGER NOT NULL DEFAULT 0,
  sort_order  INTEGER NOT NULL DEFAULT 0,
  archived    INTEGER NOT NULL DEFAULT 0,
  data_json   TEXT NOT NULL,
  updated_at  TEXT NOT NULL,
  deleted_at  TEXT,
  PRIMARY KEY (server_id, id)
);`;

const ROOMS_DDL = `
CREATE TABLE IF NOT EXISTS rooms (
  server_id              TEXT NOT NULL,
  id                     INTEGER NOT NULL,
  space_id               INTEGER NOT NULL,
  parent_id              INTEGER,
  task_id                INTEGER,
  name                   TEXT NOT NULL,
  kind                   TEXT NOT NULL,
  visibility             TEXT NOT NULL,
  archived               INTEGER NOT NULL DEFAULT 0,
  starred                INTEGER NOT NULL DEFAULT 0,
  unread_count           INTEGER NOT NULL DEFAULT 0,
  needs_count            INTEGER NOT NULL DEFAULT 0,
  last_message_id        INTEGER,
  last_message_preview   TEXT,
  last_message_at        TEXT,
  last_mine              INTEGER NOT NULL DEFAULT 0,
  lead_agent_id          TEXT,
  group_brief            TEXT,
  group_brief_version    INTEGER NOT NULL DEFAULT 0,
  group_brief_updated_by TEXT,
  notification_mode      TEXT,
  oldest_loaded_msg_id   INTEGER,
  newest_loaded_msg_id   INTEGER,
  has_earlier            INTEGER NOT NULL DEFAULT 1,
  data_json              TEXT NOT NULL,
  updated_at             TEXT NOT NULL,
  deleted_at             TEXT,
  PRIMARY KEY (server_id, id)
);
CREATE INDEX IF NOT EXISTS idx_rooms_space_activity
  ON rooms (server_id, archived, space_id, last_message_at DESC);`;

const AGENTS_DDL = `
CREATE TABLE IF NOT EXISTS agents (
  server_id           TEXT NOT NULL,
  id                  TEXT NOT NULL,
  name                TEXT NOT NULL,
  role                TEXT,
  persona_summary     TEXT,
  instructions        TEXT,
  avatar              TEXT,
  home_space_id       INTEGER NOT NULL,
  principal_kind      TEXT NOT NULL,
  active              INTEGER NOT NULL DEFAULT 1,
  availability_status TEXT NOT NULL DEFAULT 'available',
  dm_room_id          INTEGER,
  brain_model         TEXT,
  brain_provider      TEXT,
  brain_json          TEXT,
  spaces_json         TEXT NOT NULL DEFAULT '[]',
  notification_mode   TEXT,
  monthly_limit_cents INTEGER,
  budget_spent_cents  INTEGER NOT NULL DEFAULT 0,
  data_json           TEXT NOT NULL,
  etag                TEXT,
  updated_at          TEXT NOT NULL,
  deleted_at          TEXT,
  PRIMARY KEY (server_id, id)
);
CREATE INDEX IF NOT EXISTS idx_agents_space
  ON agents (server_id, home_space_id, active);`;

const ROOM_MEMBERS_DDL = `
CREATE TABLE IF NOT EXISTS room_members (
  server_id                 TEXT NOT NULL,
  room_id                   INTEGER NOT NULL,
  agent_id                  TEXT NOT NULL,
  mode                      TEXT NOT NULL CHECK (mode IN ('active', 'listen', 'mention')),
  is_lead                   INTEGER NOT NULL DEFAULT 0,
  is_guest                  INTEGER NOT NULL DEFAULT 0,
  share_past_messages       INTEGER NOT NULL DEFAULT 1,
  history_cutoff_message_id INTEGER,
  joined_at                 TEXT NOT NULL,
  availability_status       TEXT NOT NULL DEFAULT 'available',
  data_json                 TEXT NOT NULL,
  updated_at                TEXT NOT NULL,
  PRIMARY KEY (server_id, room_id, agent_id)
);
CREATE INDEX IF NOT EXISTS idx_room_members_agent
  ON room_members (server_id, agent_id);`;

const MESSAGES_DDL = `
CREATE TABLE IF NOT EXISTS messages (
  server_id         TEXT NOT NULL,
  room_id           INTEGER NOT NULL,
  id                INTEGER NOT NULL,
  client_id         TEXT,
  sender_kind       TEXT NOT NULL,
  sender_id         TEXT,
  agent_id          TEXT,
  author_name       TEXT,
  body_text         TEXT NOT NULL DEFAULT '',
  blocks_json       TEXT NOT NULL DEFAULT '[]',
  reply_to_id       INTEGER,
  is_guest_authored INTEGER NOT NULL DEFAULT 0,
  created_at        TEXT NOT NULL,
  updated_at        TEXT NOT NULL,
  deleted_at        TEXT,
  PRIMARY KEY (server_id, room_id, id)
);
CREATE INDEX IF NOT EXISTS idx_messages_room_page
  ON messages (server_id, room_id, id DESC);
CREATE UNIQUE INDEX IF NOT EXISTS idx_messages_client_id
  ON messages (server_id, client_id)
  WHERE client_id IS NOT NULL;`;

const MESSAGES_FTS_DROP_DDL = `
DROP TRIGGER IF EXISTS messages_fts_ai;
DROP TRIGGER IF EXISTS messages_fts_ad;
DROP TRIGGER IF EXISTS messages_fts_au;
DROP TABLE IF EXISTS messages_fts;
`;

const MESSAGES_FTS_DDL = `
CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
  body_text,
  content='messages',
  content_rowid='rowid',
  tokenize='unicode61'
);
CREATE TRIGGER IF NOT EXISTS messages_fts_ai AFTER INSERT ON messages BEGIN
  INSERT INTO messages_fts(rowid, body_text) VALUES (new.rowid, new.body_text);
END;
CREATE TRIGGER IF NOT EXISTS messages_fts_ad AFTER DELETE ON messages BEGIN
  INSERT INTO messages_fts(messages_fts, rowid, body_text) VALUES ('delete', old.rowid, old.body_text);
END;
CREATE TRIGGER IF NOT EXISTS messages_fts_au AFTER UPDATE OF body_text ON messages BEGIN
  INSERT INTO messages_fts(messages_fts, rowid, body_text) VALUES ('delete', old.rowid, old.body_text);
  INSERT INTO messages_fts(rowid, body_text) VALUES (new.rowid, new.body_text);
END;
`;

const THREADS_DDL = `
CREATE TABLE IF NOT EXISTS threads (
  server_id         TEXT NOT NULL,
  id                INTEGER NOT NULL,
  room_id           INTEGER,
  space_id          INTEGER,
  parent_room_id    INTEGER,
  task_id           INTEGER,
  title             TEXT NOT NULL,
  status            TEXT NOT NULL,
  phase             TEXT,
  urgency_tier      TEXT,
  assignee_agent_id TEXT,
  needs_you         INTEGER NOT NULL DEFAULT 0,
  work_stage        TEXT,
  work_kind         TEXT,
  closure_kind      TEXT,
  first_done_at     TEXT,
  needs_decision    INTEGER NOT NULL DEFAULT 0,
  blocked           INTEGER NOT NULL DEFAULT 0,
  shipped_label     TEXT,
  regression_found  INTEGER NOT NULL DEFAULT 0,
  lead_kind         TEXT,
  lead_agent_id     TEXT,
  summary_json      TEXT NOT NULL,
  detail_json       TEXT,
  etag              TEXT,
  detail_fetched_at TEXT,
  updated_at        TEXT NOT NULL,
  deleted_at        TEXT,
  PRIMARY KEY (server_id, id)
);
CREATE INDEX IF NOT EXISTS idx_threads_needs_updated
  ON threads (server_id, needs_you DESC, updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_threads_board_stage
  ON threads (server_id, space_id, work_kind, work_stage, needs_you DESC, updated_at DESC);`;

const WORK_ITEM_ASSIGNMENTS_DDL = `
CREATE TABLE IF NOT EXISTS work_item_assignments (
  server_id      TEXT NOT NULL,
  thread_id      INTEGER NOT NULL,
  id             INTEGER NOT NULL,
  principal_kind TEXT NOT NULL CHECK (principal_kind IN ('human', 'agent', 'plugin', 'system')),
  agent_id       TEXT,
  display_name   TEXT NOT NULL,
  role           TEXT NOT NULL CHECK (role IN ('lead', 'contributor', 'reviewer', 'approver')),
  assigned_at    TEXT NOT NULL,
  data_json      TEXT NOT NULL,
  updated_at     TEXT NOT NULL,
  PRIMARY KEY (server_id, thread_id, id)
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_wia_single_lead
  ON work_item_assignments (server_id, thread_id) WHERE role = 'lead';
CREATE INDEX IF NOT EXISTS idx_wia_agent_role
  ON work_item_assignments (server_id, agent_id, role) WHERE agent_id IS NOT NULL;`;

const WORK_ITEM_CHECKS_DDL = `
CREATE TABLE IF NOT EXISTS work_item_checks (
  server_id                TEXT NOT NULL,
  thread_id                INTEGER NOT NULL,
  id                       INTEGER NOT NULL,
  kind                     TEXT NOT NULL CHECK (kind IN ('children_done', 'pr_merged', 'ci_green', 'owner_accepted', 'artifact_attached', 'custom')),
  label                    TEXT NOT NULL,
  target_ref               TEXT,
  required                 INTEGER NOT NULL DEFAULT 1 CHECK (required IN (0, 1)),
  status                   TEXT NOT NULL CHECK (status IN ('pending', 'passed', 'failed', 'waived')),
  satisfied_by_evidence_id INTEGER,
  satisfied_at             TEXT,
  waive_reason             TEXT,
  data_json                TEXT NOT NULL,
  updated_at               TEXT NOT NULL,
  PRIMARY KEY (server_id, thread_id, id)
);
CREATE INDEX IF NOT EXISTS idx_wic_thread_status
  ON work_item_checks (server_id, thread_id, required, status);`;

const WORK_ITEM_EVIDENCE_DDL = `
CREATE TABLE IF NOT EXISTS work_item_evidence (
  server_id     TEXT NOT NULL,
  thread_id     INTEGER NOT NULL,
  id            INTEGER NOT NULL,
  kind          TEXT NOT NULL CHECK (kind IN ('pr', 'ci_suite', 'commit', 'in_build', 'deployed', 'approval', 'artifact')),
  external_uri  TEXT NOT NULL,
  external_id   TEXT,
  commit_sha    TEXT,
  state         TEXT NOT NULL CHECK (state IN ('open', 'pending', 'passed', 'failed', 'merged', 'closed', 'reverted')),
  trust_level   TEXT NOT NULL CHECK (trust_level IN ('verified_external', 'verified_human', 'kernel_observed', 'unverified_claim')),
  source_plugin TEXT NOT NULL,
  observed_at   TEXT NOT NULL,
  updated_at    TEXT NOT NULL,
  data_json     TEXT NOT NULL,
  PRIMARY KEY (server_id, thread_id, id)
);
CREATE INDEX IF NOT EXISTS idx_wie_thread_kind
  ON work_item_evidence (server_id, thread_id, kind, state);
CREATE INDEX IF NOT EXISTS idx_wie_commit_sha
  ON work_item_evidence (server_id, commit_sha) WHERE commit_sha IS NOT NULL;`;

const WORK_ITEM_RELATIONS_DDL = `
CREATE TABLE IF NOT EXISTS work_item_relations (
  server_id         TEXT NOT NULL,
  thread_id         INTEGER NOT NULL,
  id                INTEGER NOT NULL,
  direction         TEXT NOT NULL CHECK (direction IN ('outgoing', 'incoming')),
  kind              TEXT NOT NULL CHECK (kind IN ('blocks', 'depends_on', 'regression_of', 'duplicates', 'relates_to')),
  related_thread_id INTEGER NOT NULL,
  related_key       TEXT NOT NULL,
  related_title     TEXT NOT NULL,
  related_stage     TEXT NOT NULL CHECK (related_stage IN ('backlog', 'todo', 'working', 'in_review', 'done', 'canceled')),
  note              TEXT,
  created_at        TEXT NOT NULL,
  data_json         TEXT NOT NULL,
  updated_at        TEXT NOT NULL,
  PRIMARY KEY (server_id, thread_id, id)
);
CREATE INDEX IF NOT EXISTS idx_wir_thread_kind
  ON work_item_relations (server_id, thread_id, kind, direction);`;

const WORK_ITEM_EVENTS_DDL = `
CREATE TABLE IF NOT EXISTS work_item_events (
  server_id   TEXT NOT NULL,
  thread_id   INTEGER NOT NULL,
  id          INTEGER NOT NULL,
  kind        TEXT NOT NULL CHECK (kind IN ('created', 'status_changed', 'manual_close', 'reverted_before_ship', 'regression_linked', 'assignee_changed', 'check_updated', 'check_waived', 'owner_accepted', 'evidence_recorded')),
  from_status TEXT,
  to_status   TEXT,
  actor_kind  TEXT NOT NULL CHECK (actor_kind IN ('human', 'agent', 'plugin', 'system')),
  actor_id    TEXT,
  reason      TEXT,
  evidence_id INTEGER,
  at          TEXT NOT NULL,
  data_json   TEXT NOT NULL,
  updated_at  TEXT NOT NULL,
  PRIMARY KEY (server_id, thread_id, id)
);
CREATE INDEX IF NOT EXISTS idx_wiev_thread_time
  ON work_item_events (server_id, thread_id, at ASC, id ASC);`;

const ENTITIES_CACHE_DDL = `
CREATE TABLE IF NOT EXISTS entities_cache (
  server_id    TEXT NOT NULL,
  kind         TEXT NOT NULL,
  entity_key   TEXT NOT NULL,
  room_id      INTEGER,
  payload_json TEXT NOT NULL,
  etag         TEXT,
  sync_seq     INTEGER NOT NULL DEFAULT 0,
  updated_at   TEXT NOT NULL,
  expires_at   TEXT,
  PRIMARY KEY (server_id, kind, entity_key)
);
CREATE INDEX IF NOT EXISTS idx_entities_cache_room
  ON entities_cache (server_id, room_id, kind);`;

const DRAFTS_DDL = `
CREATE TABLE IF NOT EXISTS drafts (
  server_id        TEXT NOT NULL,
  room_id          INTEGER NOT NULL,
  text             TEXT NOT NULL DEFAULT '',
  quotes_json      TEXT NOT NULL DEFAULT '[]',
  attachments_json TEXT NOT NULL DEFAULT '[]',
  updated_at       TEXT NOT NULL,
  PRIMARY KEY (server_id, room_id)
);`;

const OUTBOX_DDL = `
CREATE TABLE IF NOT EXISTS outbox (
  server_id     TEXT NOT NULL,
  client_id     TEXT NOT NULL,
  kind          TEXT NOT NULL,
  room_id       INTEGER,
  target_id     TEXT,
  payload_json  TEXT NOT NULL,
  status        TEXT NOT NULL CHECK (status IN ('pending', 'sending', 'failed', 'review')),
  attempts      INTEGER NOT NULL DEFAULT 0,
  next_retry_at TEXT,
  last_error    TEXT,
  created_at    TEXT NOT NULL,
  updated_at    TEXT NOT NULL,
  PRIMARY KEY (server_id, client_id)
);
CREATE INDEX IF NOT EXISTS idx_outbox_pending
  ON outbox (server_id, status, next_retry_at ASC, created_at ASC);`;

function migrateOutboxReviewStatusIfNeeded(db: SqliteAdapter): void {
  const row = db.getFirstSync<{ sql: string | null }>("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'outbox'");
  if (!row?.sql || row.sql.includes("'review'")) return;
  db.execSync(`
CREATE TABLE outbox_v2 (
  server_id     TEXT NOT NULL,
  client_id     TEXT NOT NULL,
  kind          TEXT NOT NULL,
  room_id       INTEGER,
  target_id     TEXT,
  payload_json  TEXT NOT NULL,
  status        TEXT NOT NULL CHECK (status IN ('pending', 'sending', 'failed', 'review')),
  attempts      INTEGER NOT NULL DEFAULT 0,
  next_retry_at TEXT,
  last_error    TEXT,
  created_at    TEXT NOT NULL,
  updated_at    TEXT NOT NULL,
  PRIMARY KEY (server_id, client_id)
);
INSERT INTO outbox_v2 (server_id, client_id, kind, room_id, target_id, payload_json, status, attempts, next_retry_at, last_error, created_at, updated_at)
SELECT server_id, client_id, kind, room_id, target_id, payload_json, status, attempts, next_retry_at, last_error, created_at, updated_at FROM outbox;
DROP TABLE outbox;
ALTER TABLE outbox_v2 RENAME TO outbox;
CREATE INDEX IF NOT EXISTS idx_outbox_pending
  ON outbox (server_id, status, next_retry_at ASC, created_at ASC);`);
}

const MEDIA_CACHE_DDL = `
CREATE TABLE IF NOT EXISTS media_cache (
  server_id        TEXT NOT NULL,
  media_key        TEXT NOT NULL,
  local_path       TEXT NOT NULL,
  mime_type        TEXT NOT NULL,
  width            INTEGER,
  height           INTEGER,
  byte_size        INTEGER NOT NULL,
  etag             TEXT,
  last_accessed_at TEXT NOT NULL,
  created_at       TEXT NOT NULL,
  PRIMARY KEY (server_id, media_key)
);
CREATE INDEX IF NOT EXISTS idx_media_cache_lru
  ON media_cache (server_id, last_accessed_at ASC);`;

const ALL_DDL_STATEMENTS: readonly string[] = [
  SYNC_META_DDL,
  SPACES_DDL,
  ROOMS_DDL,
  AGENTS_DDL,
  ROOM_MEMBERS_DDL,
  MESSAGES_DDL,
  THREADS_DDL,
  WORK_ITEM_ASSIGNMENTS_DDL,
  WORK_ITEM_CHECKS_DDL,
  WORK_ITEM_EVIDENCE_DDL,
  WORK_ITEM_RELATIONS_DDL,
  WORK_ITEM_EVENTS_DDL,
  ENTITIES_CACHE_DDL,
  DRAFTS_DDL,
  OUTBOX_DDL,
  MEDIA_CACHE_DDL,
];

const SERVER_SYNCED_DDL_STATEMENTS: readonly string[] = [
  SPACES_DDL,
  ROOMS_DDL,
  AGENTS_DDL,
  ROOM_MEMBERS_DDL,
  MESSAGES_DDL,
  THREADS_DDL,
  WORK_ITEM_ASSIGNMENTS_DDL,
  WORK_ITEM_CHECKS_DDL,
  WORK_ITEM_EVIDENCE_DDL,
  WORK_ITEM_RELATIONS_DDL,
  WORK_ITEM_EVENTS_DDL,
  ENTITIES_CACHE_DDL,
];

const SERVER_SYNCED_DDL_NAMES_DROP_ORDER: readonly ServerSyncedTableName[] = [
  "messages",
  "room_members",
  "work_item_events",
  "work_item_checks",
  "work_item_evidence",
  "work_item_assignments",
  "work_item_relations",
  "threads",
  "entities_cache",
  "rooms",
  "agents",
  "spaces",
];

/**
 * Idempotently creates the `messages_fts` FTS5 virtual table and insert/update/delete triggers,
 * backfilling any pre-existing `messages` rows when the table is first introduced.
 * Returns `false` cleanly if the underlying SQLite build does not include FTS5.
 */
export function ensureMessagesFts(db: SqliteAdapter): boolean {
  try {
    return db.withTransactionSync(() => {
      const existed =
        db.getFirstSync<{ name: string }>("SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?", [MESSAGES_FTS_TABLE]) !==
        null;
      db.execSync(MESSAGES_FTS_DDL);
      if (!existed) {
        db.execSync("INSERT INTO messages_fts(messages_fts) VALUES('rebuild');");
      }
      return true;
    });
  } catch {
    return false;
  }
}

export interface MigrationResult {
  upgraded: boolean;
  rebootstrapRequired: boolean;
  previousVersions: number[];
  schemaVersion: number;
  fts5Enabled: boolean;
}

export interface InitializeSchemaOptions {
  targetVersion?: number;
  now?: () => string;
}

/**
 * Applies connection and performance tuning pragmas and initializes or migrates all 16 mirror tables
 * plus the optional `messages_fts` FTS5 index.
 * On an incompatible `sync_meta.schema_version` (or an unseeded legacy `threads` table lacking v2
 * lifecycle columns), drops and recreates only server-synced tables and resets `last_seq = 0`,
 * preserving local `drafts`, pending `outbox`, and `media_cache` intact.
 */
export function initializeMirrorSchema(db: SqliteAdapter, options: InitializeSchemaOptions = {}): MigrationResult {
  const targetVersion = options.targetVersion ?? MIRROR_SCHEMA_VERSION;
  const nowIso = (options.now ?? (() => new Date().toISOString()))();

  db.execSync(MIRROR_PRAGMAS);

  const hasSyncMeta =
    db.getFirstSync<{ name: string }>("SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'sync_meta'") !== null;

  let previousVersions: number[] = [];
  if (hasSyncMeta) {
    const rows = db.getAllSync<{ schema_version: number }>("SELECT DISTINCT schema_version FROM sync_meta");
    previousVersions = rows.map((row) => Number(row.schema_version));
  }

  const hasLegacyThreadsWithoutV2Cols =
    db.getFirstSync<{ name: string }>("SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'threads'") !== null &&
    !db.getAllSync<{ name: string }>("PRAGMA table_info(threads)").some((col) => col.name === "work_stage");

  const incompatible = previousVersions.some((version) => version !== targetVersion) || hasLegacyThreadsWithoutV2Cols;

  const core = db.withTransactionSync<{ upgraded: boolean; rebootstrapRequired: boolean }>(() => {
    if (incompatible) {
      db.execSync(MESSAGES_FTS_DROP_DDL);
      for (const table of SERVER_SYNCED_DDL_NAMES_DROP_ORDER) {
        db.execSync(`DROP TABLE IF EXISTS ${table}`);
      }
      for (const ddl of SERVER_SYNCED_DDL_STATEMENTS) {
        db.execSync(ddl);
      }
      // Ensure local-only tables remain intact and exist even if migrating from a partial older schema.
      db.execSync(SYNC_META_DDL);
      db.execSync(DRAFTS_DDL);
      db.execSync(OUTBOX_DDL);
      migrateOutboxReviewStatusIfNeeded(db);
      db.execSync(MEDIA_CACHE_DDL);
      db.runSync(
        `UPDATE sync_meta
         SET last_seq = 0, bootstrap_at = NULL, etag = NULL, schema_version = ?, updated_at = ?`,
        [targetVersion, nowIso],
      );
      return { upgraded: true, rebootstrapRequired: true };
    }

    for (const ddl of ALL_DDL_STATEMENTS) {
      db.execSync(ddl);
    }
    migrateOutboxReviewStatusIfNeeded(db);
    return { upgraded: false, rebootstrapRequired: false };
  });

  // Run FTS5 setup in its own transaction so SQLite builds without FTS5 fall back gracefully.
  const fts5Enabled = ensureMessagesFts(db);

  return {
    upgraded: core.upgraded,
    rebootstrapRequired: core.rebootstrapRequired,
    previousVersions,
    schemaVersion: targetVersion,
    fts5Enabled,
  };
}
