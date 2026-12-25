import type { Agent, AgentInfoResponse, AgentRow } from "@opensecond/api-types";
import { asString, isAgentInfoResponse, normalizePrincipalKind, parseJsonSafe, serializeAgent, type MirrorAgentRecord } from "../mappers";
import { assertServerId } from "../serverId";
import type { SqliteAsyncTransaction, SqlParam, SqlRow } from "../sqlite";
import type { MirrorStoreContext } from "./context";

const UPSERT_AGENT_SQL = `INSERT INTO agents (
  server_id, id, name, role, persona_summary, instructions, avatar,
  home_space_id, principal_kind, active, availability_status, dm_room_id,
  brain_model, brain_provider, brain_json, spaces_json,
  notification_mode, monthly_limit_cents, budget_spent_cents,
  data_json, etag, updated_at, deleted_at
)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)
ON CONFLICT(server_id, id) DO UPDATE SET
  name = excluded.name,
  role = COALESCE(excluded.role, agents.role),
  persona_summary = COALESCE(excluded.persona_summary, agents.persona_summary),
  instructions = COALESCE(excluded.instructions, agents.instructions),
  avatar = COALESCE(excluded.avatar, agents.avatar),
  home_space_id = excluded.home_space_id,
  principal_kind = excluded.principal_kind,
  active = excluded.active,
  availability_status = excluded.availability_status,
  dm_room_id = COALESCE(excluded.dm_room_id, agents.dm_room_id),
  brain_model = COALESCE(excluded.brain_model, agents.brain_model),
  brain_provider = COALESCE(excluded.brain_provider, agents.brain_provider),
  brain_json = COALESCE(excluded.brain_json, agents.brain_json),
  spaces_json = CASE WHEN ? = 1 THEN excluded.spaces_json ELSE agents.spaces_json END,
  notification_mode = COALESCE(excluded.notification_mode, agents.notification_mode),
  monthly_limit_cents = COALESCE(excluded.monthly_limit_cents, agents.monthly_limit_cents),
  budget_spent_cents = excluded.budget_spent_cents,
  data_json = CASE WHEN ? = 1 THEN excluded.data_json ELSE agents.data_json END,
  etag = COALESCE(excluded.etag, agents.etag),
  updated_at = excluded.updated_at,
  deleted_at = NULL`;

export function rowToAgent(row: SqlRow): MirrorAgentRecord {
  const id = String(row.id);
  const data = parseJsonSafe<Agent | AgentRow | AgentInfoResponse>(row.data_json as string, {
    id,
    name: String(row.name),
    enabled: Number(row.active ?? 1) === 1,
    homeSpace: Number(row.home_space_id ?? 1),
    principal: "owner",
  });
  return {
    serverId: String(row.server_id),
    id,
    name: String(row.name),
    role: (row.role as string | null) ?? null,
    personaSummary: (row.persona_summary as string | null) ?? null,
    instructions: (row.instructions as string | null) ?? null,
    avatar: (row.avatar as string | null) ?? null,
    homeSpaceId: Number(row.home_space_id ?? 1),
    principalKind: normalizePrincipalKind(row.principal_kind as string | null),
    active: Number(row.active ?? 1) === 1,
    availabilityStatus: asString(row.availability_status, "available"),
    dmRoomId: row.dm_room_id == null ? null : Number(row.dm_room_id),
    brainModel: (row.brain_model as string | null) ?? null,
    brainProvider: (row.brain_provider as string | null) ?? null,
    brain: parseJsonSafe(row.brain_json as string | null, null),
    spaces: parseJsonSafe<number[]>(row.spaces_json as string | null, []),
    notificationMode: (row.notification_mode as string | null) ?? null,
    monthlyLimitCents: row.monthly_limit_cents == null ? null : Number(row.monthly_limit_cents),
    budgetSpentCents: Number(row.budget_spent_cents ?? 0),
    data,
    etag: (row.etag as string | null) ?? null,
    updatedAt: asString(row.updated_at),
    deletedAt: (row.deleted_at as string | null) ?? null,
  };
}

function agentParams(sid: string, agent: Agent | AgentRow | AgentInfoResponse, ts: string, etag?: string | null): SqlParam[] {
  const serialized = serializeAgent(agent, ts, etag);
  const isFullInfo = isAgentInfoResponse(agent) ? 1 : 0;
  return [
    sid,
    serialized.id,
    serialized.name,
    serialized.role,
    serialized.persona_summary,
    serialized.instructions,
    serialized.avatar,
    serialized.home_space_id,
    serialized.principal_kind,
    serialized.active,
    serialized.availability_status,
    serialized.dm_room_id,
    serialized.brain_model,
    serialized.brain_provider,
    serialized.brain_json,
    serialized.spaces_json,
    serialized.notification_mode,
    serialized.monthly_limit_cents,
    serialized.budget_spent_cents,
    serialized.data_json,
    serialized.etag,
    serialized.updated_at,
    isFullInfo,
    isFullInfo,
  ];
}

export function createAgentsStore(ctx: MirrorStoreContext) {
  function listAgents(serverId: string): MirrorAgentRecord[] {
    const sid = assertServerId(serverId);
    return ctx.adapter
      .getAllSync(
        "SELECT * FROM agents WHERE server_id = ? AND deleted_at IS NULL ORDER BY CASE WHEN id = 'main' THEN 0 ELSE 1 END, name ASC",
        [sid],
      )
      .map(rowToAgent);
  }

  function getAgent(serverId: string, agentId: string): MirrorAgentRecord | null {
    const sid = assertServerId(serverId);
    const row = ctx.adapter.getFirstSync("SELECT * FROM agents WHERE server_id = ? AND id = ? AND deleted_at IS NULL", [sid, agentId]);
    return row ? rowToAgent(row) : null;
  }

  function upsertAgents(serverId: string, agents: readonly (Agent | AgentRow | AgentInfoResponse)[], etag?: string | null): void {
    const sid = assertServerId(serverId);
    const ts = ctx.now();
    ctx.adapter.withTransactionSync(() => {
      for (const agent of agents) {
        ctx.adapter.runSync(UPSERT_AGENT_SQL, agentParams(sid, agent, ts, etag));
      }
    });
  }

  async function upsertAgentsAsync(
    tx: SqliteAsyncTransaction,
    serverId: string,
    agents: readonly (Agent | AgentRow | AgentInfoResponse)[],
    etag?: string | null,
  ): Promise<void> {
    const sid = assertServerId(serverId);
    const ts = ctx.now();
    for (const agent of agents) {
      await tx.runAsync(UPSERT_AGENT_SQL, agentParams(sid, agent, ts, etag));
    }
  }

  function deleteAgent(serverId: string, agentId: string): void {
    const sid = assertServerId(serverId);
    ctx.adapter.withTransactionSync(() => {
      ctx.adapter.runSync("DELETE FROM room_members WHERE server_id = ? AND agent_id = ?", [sid, agentId]);
      ctx.adapter.runSync("DELETE FROM agents WHERE server_id = ? AND id = ?", [sid, agentId]);
    });
  }

  return {
    listAgents,
    getAgent,
    upsertAgents,
    upsertAgentsAsync,
    deleteAgent,
  };
}
