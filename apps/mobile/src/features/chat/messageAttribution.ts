import type { AgentRow, ChatMsg, RoomRow } from "@/api";
import type { CastRole } from "@/theme";
import { castRoleFor } from "@/ui/coreCast";

export interface ResolvedMobileMessageAuthor {
  agentId: string | null;
  authorName: string;
  role: CastRole;
  isMultiAgentChannel: boolean;
  showAuthorHeader: boolean;
}

/**
 * Resolves compact per-message `authorAgentId` attribution for Mobile chat transcripts.
 * Multi-agent Channels always display the teammate's avatar tile and name, even in the warm look.
 * Private 1:1 DMs stay quiet unless replying to a specific `@mention`.
 */
export function resolveMobileMessageAuthor(input: {
  message: Pick<ChatMsg, "authorAgentId">;
  agents?: readonly AgentRow[] | null;
  room?: Pick<RoomRow, "id" | "kind" | "agents"> | null;
  fallbackAuthor: string;
  isDirectDm?: boolean;
  replyingTo?: string | null;
  warmLook?: boolean;
}): ResolvedMobileMessageAuthor {
  const { message, agents, room, fallbackAuthor, isDirectDm = false, replyingTo, warmLook = false } = input;
  const authorAgentId = message.authorAgentId?.trim() || null;

  const primaryAgent = room != null ? (agents ?? []).find((a) => (a.dmRoomId ?? a.room) === room.id) : undefined;
  const primaryAgentId = primaryAgent?.id ?? (room?.id === 1 ? "main" : null);

  const isMultiAgentChannel =
    !isDirectDm && ((room?.agents?.length ?? 0) > 1 || Boolean(authorAgentId && primaryAgentId && authorAgentId !== primaryAgentId));

  const matchedAgent = authorAgentId ? (agents ?? []).find((a) => a.id === authorAgentId) : undefined;
  const matchedRoster = authorAgentId ? room?.agents?.find((r) => r.agent === authorAgentId) : undefined;
  const authorName =
    matchedAgent?.name?.trim() ||
    matchedRoster?.name?.trim() ||
    (authorAgentId === "main" ? fallbackAuthor : (authorAgentId ?? fallbackAuthor));
  const roleId = authorAgentId ?? primaryAgentId ?? "main";
  const role = castRoleFor({ id: roleId, name: authorName, lead: roleId === "main" });

  const showAuthorHeader = isMultiAgentChannel || !warmLook || Boolean(replyingTo);

  return {
    agentId: authorAgentId ?? primaryAgentId,
    authorName,
    role,
    isMultiAgentChannel,
    showAuthorHeader,
  };
}
