import type { AgentRow, ChatMsg, RoomRow } from "@/api/types.ts";
import { TEAMMATE_CAST, type TeammateRole } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { MAIN_AGENT_ID, agentDmRoomId } from "@/features/shell/sidebarRooms.ts";

export interface ResolvedMessageAuthor {
  agentId: string | null;
  label: string;
  role: TeammateRole;
  title: string | null;
  isMultiAgent: boolean;
}

/**
 * Resolves per-message `authorAgentId` attribution for Channels vs calm 1:1 DMs.
 * In multi-agent Channels, each teammate reply shows its own avatar tile and name.
 * In 1:1 DMs, role suffixes stay quiet to avoid visual clutter.
 */
export function resolveMessageAuthor(input: {
  message: Pick<ChatMsg, "authorAgentId">;
  agents?: readonly AgentRow[] | null;
  room?: Pick<RoomRow, "id" | "kind" | "agents"> | null;
  fallbackLabel: string;
  fallbackRole: TeammateRole;
  fallbackTitle: string | null;
  isDirectDm?: boolean;
}): ResolvedMessageAuthor {
  const { message, agents, room, fallbackLabel, fallbackRole, fallbackTitle, isDirectDm = false } = input;
  const authorAgentId = message.authorAgentId?.trim() || null;

  const primaryAgent = room != null ? (agents ?? []).find((a) => agentDmRoomId(a) === room.id) : undefined;
  const primaryAgentId = primaryAgent?.id ?? (room?.id === 1 ? MAIN_AGENT_ID : null);

  const distinctAuthorsInRoster = room?.agents?.length ?? 0;
  const isMultiAgent =
    !isDirectDm && (distinctAuthorsInRoster > 1 || Boolean(authorAgentId && primaryAgentId && authorAgentId !== primaryAgentId));

  if (!authorAgentId) {
    return {
      agentId: primaryAgentId,
      label: fallbackLabel,
      role: fallbackRole,
      title: isDirectDm && !isMultiAgent ? null : fallbackTitle,
      isMultiAgent,
    };
  }

  const matchedAgent = (agents ?? []).find((a) => a.id === authorAgentId);
  const matchedRoster = room?.agents?.find((r) => r.agent === authorAgentId);
  const label =
    matchedAgent?.name?.trim() || matchedRoster?.name?.trim() || (authorAgentId === MAIN_AGENT_ID ? fallbackLabel : authorAgentId);
  const role = castRoleFor(matchedAgent ?? { id: authorAgentId, name: label });
  const roleLabel = authorAgentId === MAIN_AGENT_ID ? "Lead" : TEAMMATE_CAST[role].label;
  const rawTitle = authorAgentId === MAIN_AGENT_ID ? "Lead" : roleLabel === label ? null : roleLabel;

  return {
    agentId: authorAgentId,
    label,
    role,
    title: isDirectDm && !isMultiAgent ? null : rawTitle,
    isMultiAgent,
  };
}
