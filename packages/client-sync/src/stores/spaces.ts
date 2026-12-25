import type { SpaceView } from "@opensecond/api-types";
import { asString, parseJsonSafe, serializeSpace, type MirrorSpaceRecord } from "../mappers";
import { assertServerId } from "../serverId";
import type { SqliteAsyncTransaction, SqlRow } from "../sqlite";
import type { MirrorStoreContext } from "./context";

const UPSERT_SPACE_SQL = `INSERT INTO spaces (server_id, id, name, kind, icon, is_personal, sort_order, archived, data_json, updated_at, deleted_at)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)
ON CONFLICT(server_id, id) DO UPDATE SET
  name = excluded.name,
  kind = excluded.kind,
  icon = excluded.icon,
  is_personal = excluded.is_personal,
  sort_order = excluded.sort_order,
  archived = excluded.archived,
  data_json = excluded.data_json,
  updated_at = excluded.updated_at,
  deleted_at = NULL`;

export function rowToSpace(row: SqlRow): MirrorSpaceRecord {
  const data = parseJsonSafe<SpaceView>(row.data_json as string, {
    id: Number(row.id),
    name: String(row.name),
    kind: String(row.kind),
    personal: Number(row.is_personal ?? 0) === 1,
    createdAt: asString(row.updated_at),
  });
  return {
    serverId: String(row.server_id),
    id: Number(row.id),
    name: String(row.name),
    kind: String(row.kind),
    icon: (row.icon as string | null) ?? null,
    isPersonal: Number(row.is_personal ?? 0) === 1,
    sortOrder: Number(row.sort_order ?? 0),
    archived: Number(row.archived ?? 0) === 1,
    data,
    updatedAt: asString(row.updated_at),
    deletedAt: (row.deleted_at as string | null) ?? null,
  };
}

export function createSpacesStore(ctx: MirrorStoreContext) {
  function listSpaces(serverId: string): MirrorSpaceRecord[] {
    const sid = assertServerId(serverId);
    return ctx.adapter
      .getAllSync("SELECT * FROM spaces WHERE server_id = ? AND deleted_at IS NULL ORDER BY sort_order ASC, id ASC", [sid])
      .map(rowToSpace);
  }

  function upsertSpaces(serverId: string, spaces: readonly SpaceView[]): void {
    const sid = assertServerId(serverId);
    const ts = ctx.now();
    ctx.adapter.withTransactionSync(() => {
      spaces.forEach((space, index) => {
        const row = serializeSpace(space, index, ts);
        ctx.adapter.runSync(UPSERT_SPACE_SQL, [
          sid,
          row.id,
          row.name,
          row.kind,
          row.icon,
          row.is_personal,
          row.sort_order,
          row.archived,
          row.data_json,
          row.updated_at,
        ]);
      });
    });
  }

  async function upsertSpacesAsync(tx: SqliteAsyncTransaction, serverId: string, spaces: readonly SpaceView[]): Promise<void> {
    const sid = assertServerId(serverId);
    const ts = ctx.now();
    for (let index = 0; index < spaces.length; index += 1) {
      const row = serializeSpace(spaces[index]!, index, ts);
      await tx.runAsync(UPSERT_SPACE_SQL, [
        sid,
        row.id,
        row.name,
        row.kind,
        row.icon,
        row.is_personal,
        row.sort_order,
        row.archived,
        row.data_json,
        row.updated_at,
      ]);
    }
  }

  function deleteSpace(serverId: string, id: number): void {
    const sid = assertServerId(serverId);
    ctx.adapter.runSync("DELETE FROM spaces WHERE server_id = ? AND id = ?", [sid, id]);
  }

  return {
    listSpaces,
    upsertSpaces,
    upsertSpacesAsync,
    deleteSpace,
  };
}
