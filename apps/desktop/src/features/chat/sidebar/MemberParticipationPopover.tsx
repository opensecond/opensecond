import { useState } from "react";
import type { AgentMode, GroupMemberMutationResponse, GroupMemberView } from "@/api/types.ts";
import { Button, CastTile, Icon, SegmentedControl, Switch, useToast } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { CANONICAL_MODE_OPTIONS, availabilityDotColor, availabilityLabel, modeDescription } from "../groupInfoModel.ts";

export interface MemberParticipationPopoverProps {
  roomId: number;
  groupSpaceName: string;
  member: GroupMemberView;
  onUpdated: (result: GroupMemberMutationResponse) => void;
  onViewAgentInfo: (agentId: string) => void;
  onClose: () => void;
}

/**
 * W13.3 Desktop inline Member Participation & History editor.
 * Canonical modes (`active`, `listen` -> Smart, `mention` -> @only) + separate Lead toggle + history sharing + remove.
 */
export function MemberParticipationPopover({
  roomId,
  groupSpaceName,
  member,
  onUpdated,
  onViewAgentInfo,
  onClose,
}: MemberParticipationPopoverProps) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const { pushToast } = useToast();
  const [busy, setBusy] = useState(false);

  const patch = async (request: { mode?: AgentMode; isLead?: boolean; sharePastMessages?: boolean }) => {
    if (!client || typeof client.updateGroupMember !== "function" || busy) return;
    setBusy(true);
    try {
      const res = await client.updateGroupMember(roomId, member.agentId, request);
      if (res.events && res.events.length > 0) {
        store.getState().appendRoomMessages(roomId, res.events);
      }
      store
        .getState()
        .refreshRoomState(roomId)
        .catch(() => undefined);
      onUpdated(res);
    } catch (err) {
      pushToast({
        tone: "danger",
        title: `Could not update ${member.name}`,
        description: err instanceof Error ? err.message : "Request failed",
      });
    } finally {
      setBusy(false);
    }
  };

  const remove = async () => {
    if (!client || typeof client.removeGroupMember !== "function" || busy) return;
    setBusy(true);
    try {
      const res = await client.removeGroupMember(roomId, member.agentId);
      if (res.events && res.events.length > 0) {
        store.getState().appendRoomMessages(roomId, res.events);
      }
      store
        .getState()
        .refreshRoomState(roomId)
        .catch(() => undefined);
      onUpdated(res);
      onClose();
    } catch (err) {
      pushToast({
        tone: "danger",
        title: `Could not remove ${member.name}`,
        description: err instanceof Error ? err.message : "Request failed",
      });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      data-testid={`member-participation-${member.agentId}`}
      className="flex flex-col gap-3 rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-surface-popover)] p-3.5 shadow-[var(--eh-shadow-lg)]"
    >
      <div className="flex items-center gap-2.5">
        <CastTile role={castRoleFor({ id: member.agentId, name: member.name })} size={36} radius={11} />
        <div className="min-w-0 flex-1">
          <div className="truncate text-body font-semibold text-[var(--eh-text)]">{member.name}</div>
          <div className="flex items-center gap-1.5 text-caption text-[var(--eh-text-faint)]">
            <span className="h-1.5 w-1.5 rounded-full" style={{ backgroundColor: availabilityDotColor(member.availabilityStatus) }} />
            <span>
              {availabilityLabel(member.availabilityStatus)} · {member.homeSpaceName}
            </span>
          </div>
        </div>
        <Button size="sm" variant="ghost" onClick={onClose}>
          Done
        </Button>
      </div>

      {member.isGuest && (
        <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-guest-border)] bg-[var(--eh-guest-bg)] px-2.5 py-1.5 text-caption text-[var(--eh-guest-ink)]">
          Guest from {member.homeSpaceName} — isolated to this group
        </div>
      )}

      <div className="flex flex-col gap-1.5">
        <span className="text-caption font-medium text-[var(--eh-text-muted)]">How {member.name} participates here</span>
        <SegmentedControl
          aria-label={`${member.name} participation mode`}
          size="sm"
          value={member.mode}
          onChange={(mode) => {
            if (mode !== member.mode) {
              patch({ mode }).catch(() => undefined);
            }
          }}
          options={CANONICAL_MODE_OPTIONS}
        />
        <span className="text-micro text-[var(--eh-text-faint)]">{modeDescription(member.mode)}</span>
      </div>

      <div className="flex items-center justify-between gap-2 border-t border-[var(--eh-border-subtle)] pt-2.5">
        <div>
          <div className="text-list font-medium text-[var(--eh-text)]">Group Lead</div>
          <div className="text-micro text-[var(--eh-text-faint)]">Coordinates handoffs in this group.</div>
        </div>
        <Switch
          data-testid={`member-lead-toggle-${member.agentId}`}
          checked={Boolean(member.isLead)}
          disabled={busy}
          aria-label={`${member.name} group lead`}
          onCheckedChange={(isLead) => {
            patch({ isLead }).catch(() => undefined);
          }}
        />
      </div>

      <div className="flex items-center justify-between gap-2 border-t border-[var(--eh-border-subtle)] pt-2.5">
        <div>
          <div className="text-list font-medium text-[var(--eh-text)]">Share past messages</div>
          <div className="text-micro text-[var(--eh-text-faint)]">
            {member.isGuest
              ? "Guest — isolated to this group"
              : member.sharePastMessages
                ? `Can read earlier messages in ${groupSpaceName}.`
                : "Only sees messages from join onward."}
          </div>
        </div>
        <Switch
          data-testid={`member-history-toggle-${member.agentId}`}
          checked={member.sharePastMessages}
          disabled={busy}
          aria-label={`Share past messages with ${member.name}`}
          onCheckedChange={(sharePastMessages) => {
            patch({ sharePastMessages }).catch(() => undefined);
          }}
        />
      </div>

      <div className="flex items-center justify-between gap-2 border-t border-[var(--eh-border-subtle)] pt-2.5">
        <Button size="sm" variant="secondary" onClick={() => onViewAgentInfo(member.agentId)}>
          <Icon name="user" className="h-3.5 w-3.5" aria-hidden="true" />
          Agent info
        </Button>
        <Button
          size="sm"
          variant="ghost"
          data-testid={`member-remove-btn-${member.agentId}`}
          disabled={busy}
          onClick={() => {
            remove().catch(() => undefined);
          }}
          className="text-[var(--eh-guest-ink)] hover:bg-[var(--eh-guest-bg)]"
        >
          Remove
        </Button>
      </div>
    </div>
  );
}
