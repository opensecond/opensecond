import { useEffect, useMemo, useState } from "react";
import type { AgentMode, AgentRow, GroupMemberMutationResponse, MentionCandidatesResponse, RoomMentionCandidate } from "@/api/types.ts";
import { Button, CastTile, Icon, Input, SegmentedControl, Switch, cn, useToast } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { CANONICAL_MODE_OPTIONS } from "../groupInfoModel.ts";

export interface AddMembersPopoverProps {
  roomId: number;
  spaceName: string;
  onAdded: (result: GroupMemberMutationResponse) => void;
  onClose: () => void;
}

/**
 * W13.2 / W13.5 Desktop Add Members Popover.
 * Clearly separates same-Space teammates from cross-Space Guests, defaults mode to Smart (`listen`),
 * and defaults `sharePastMessages` ON for same-Space agents / OFF for cross-Space Guests.
 */
export function AddMembersPopover({ roomId, spaceName, onAdded, onClose }: AddMembersPopoverProps) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const state = useWorkspace((s) => s.state);
  const spaces = useWorkspace((s) => s.spaces);
  const { pushToast } = useToast();

  const [query, setQuery] = useState("");
  const [data, setData] = useState<MentionCandidatesResponse | null>(null);
  const [loading, setLoading] = useState(false);
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [joinMode, setJoinMode] = useState<AgentMode>("listen");
  const [shareOverrides, setShareOverrides] = useState<Record<string, boolean>>({});
  const [saving, setSaving] = useState(false);

  const isLive = connectionMode !== "preview" && client != null && typeof client.getMentionCandidates === "function";

  useEffect(() => {
    if (!isLive || !client) {
      // Preview fallback derived strictly from state + spaces.
      const room = state?.rooms?.find((r) => r.id === roomId);
      const roomSpaceId = room?.space ?? 1;
      const roomSpaceName = spaces.find((s) => s.id === roomSpaceId)?.name ?? spaceName;
      const existing = new Set((room?.agents ?? []).map((a) => a.agent));
      const needle = query.trim().toLowerCase();
      const mapRow = (a: AgentRow): RoomMentionCandidate => {
        const homeId = a.homeSpace ?? 1;
        const homeName = spaces.find((s) => s.id === homeId)?.name ?? roomSpaceName;
        const isGuest = homeId !== roomSpaceId;
        return {
          agentId: a.id,
          name: a.name,
          role: null,
          availabilityStatus: a.enabled ? "active" : "offline",
          homeSpaceId: homeId,
          homeSpaceName: homeName,
          isCrossSpaceGuest: isGuest,
          defaultSharePastMessages: !isGuest,
          mode: "listen",
          principalKind: a.principalKind ?? "internal_specialist",
        };
      };
      const all = (state?.agents ?? []).filter((a) => a.enabled);
      const filtered = needle
        ? all.filter((a) => {
            const homeName = spaces.find((s) => s.id === (a.homeSpace ?? 1))?.name ?? "";
            return [a.id, a.name, homeName].some((v) => v.toLowerCase().includes(needle));
          })
        : all;
      setData({
        room: roomId,
        spaceId: roomSpaceId,
        spaceName: roomSpaceName,
        inGroup: filtered.filter((a) => existing.has(a.id)).map(mapRow),
        canAdd: filtered.filter((a) => !existing.has(a.id)).map(mapRow),
      });
      return undefined;
    }
    const ctrl = new AbortController();
    setLoading(true);
    const timer = setTimeout(() => {
      client
        .getMentionCandidates(roomId, query, ctrl.signal)
        .then((res) => {
          if (!ctrl.signal.aborted) setData(res);
        })
        .catch(() => {
          if (!ctrl.signal.aborted) setData(null);
        })
        .finally(() => {
          if (!ctrl.signal.aborted) setLoading(false);
        });
    }, 80);
    return () => {
      clearTimeout(timer);
      ctrl.abort();
    };
  }, [client, isLive, query, roomId, spaceName, spaces, state]);

  const resolvedSpace = data?.spaceName || spaceName;
  const inGroup = useMemo(() => data?.inGroup ?? [], [data?.inGroup]);
  const canAdd = useMemo(() => data?.canAdd ?? [], [data?.canAdd]);
  const sameSpace = useMemo(() => canAdd.filter((c) => !c.isCrossSpaceGuest), [canAdd]);
  const guests = useMemo(() => canAdd.filter((c) => c.isCrossSpaceGuest), [canAdd]);
  const inGroupSameSpace = useMemo(
    () => inGroup.filter((c) => !c.homeSpaceName || c.homeSpaceName === resolvedSpace),
    [inGroup, resolvedSpace],
  );

  const selected = useMemo(
    () => selectedIds.map((id) => canAdd.find((c) => c.agentId === id)).filter((c): c is RoomMentionCandidate => c !== undefined),
    [canAdd, selectedIds],
  );
  const selectedGuests = selected.filter((c) => c.isCrossSpaceGuest);
  const selectedSameSpace = selected.filter((c) => !c.isCrossSpaceGuest);

  const toggle = (id: string) => setSelectedIds((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]));
  const shareFor = (c: RoomMentionCandidate): boolean =>
    shareOverrides[c.agentId] ?? (c.isCrossSpaceGuest ? false : c.defaultSharePastMessages);

  const submit = async () => {
    if (selected.length === 0 || !client || saving) return;
    setSaving(true);
    try {
      const res = await client.addGroupMembers(roomId, {
        members: selected.map((c) => ({
          agentId: c.agentId,
          mode: joinMode,
          sharePastMessages: shareFor(c),
        })),
      });
      if (res.events && res.events.length > 0) {
        store.getState().appendRoomMessages(roomId, res.events);
      }
      store
        .getState()
        .refreshRoomState(roomId)
        .catch(() => undefined);
      onAdded(res);
      onClose();
    } catch (err) {
      pushToast({
        tone: "danger",
        title: "Could not add members",
        description: err instanceof Error ? err.message : "Request failed",
      });
    } finally {
      setSaving(false);
    }
  };

  const renderRow = (c: RoomMentionCandidate, disabled = false) => {
    const on = selectedIds.includes(c.agentId);
    const subtitle = c.isCrossSpaceGuest ? [c.role, c.homeSpaceName].filter(Boolean).join(" · ") : c.role || "Teammate";
    return (
      <button
        key={c.agentId}
        type="button"
        disabled={disabled}
        data-testid={`desktop-add-member-row-${c.agentId}`}
        onClick={() => toggle(c.agentId)}
        className={cn(
          "flex w-full items-center gap-2.5 rounded-[var(--eh-radius-row)] px-2 py-2 text-left transition-colors",
          disabled ? "opacity-60" : "hover:bg-[var(--eh-hover)]",
        )}
      >
        <CastTile role={castRoleFor({ id: c.agentId, name: c.name })} size={28} radius={9} />
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1.5">
            <span className="truncate text-list font-medium text-[var(--eh-text)]">{c.name}</span>
            {c.isCrossSpaceGuest && (
              <span className="shrink-0 rounded-full border border-[var(--eh-guest-border)] bg-[var(--eh-guest-bg)] px-1.5 py-0.5 text-micro font-semibold text-[var(--eh-guest-ink)]">
                Guest
              </span>
            )}
          </div>
          <div className="truncate text-caption text-[var(--eh-text-faint)]">{subtitle}</div>
        </div>
        {disabled ? (
          <span className="rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-2 py-0.5 text-micro text-[var(--eh-text-faint)]">
            In group
          </span>
        ) : (
          <span
            className={cn(
              "flex h-5 w-5 shrink-0 items-center justify-center rounded-full border",
              on ? "border-[var(--eh-sun)] bg-[var(--eh-sun)] text-[var(--eh-sun-ink)]" : "border-[var(--eh-border-heavy)] bg-transparent",
            )}
          >
            {on && <Icon name="check" className="h-3 w-3" aria-hidden="true" />}
          </span>
        )}
      </button>
    );
  };

  return (
    <div
      data-testid="add-members-popover"
      className="flex flex-col gap-3 rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-surface-popover)] p-3.5 shadow-[var(--eh-shadow-lg)]"
    >
      <div className="flex items-center justify-between gap-2">
        <div>
          <div className="text-body font-semibold text-[var(--eh-text)]">Add members</div>
          <div className="text-caption text-[var(--eh-text-faint)]">{selected.length} selected</div>
        </div>
        <div className="flex items-center gap-1.5">
          <Button size="sm" variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button
            size="sm"
            variant="primary"
            data-testid="desktop-add-members-submit"
            disabled={selected.length === 0 || saving || !isLive}
            onClick={() => {
              submit().catch(() => undefined);
            }}
          >
            {saving ? "Adding…" : "Add"}
          </Button>
        </div>
      </div>

      <Input
        data-testid="desktop-add-members-search"
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        placeholder="Search teammates or spaces…"
        aria-label="Search teammates or spaces"
      />

      {selected.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {selected.map((c) => (
            <button
              key={c.agentId}
              type="button"
              onClick={() => toggle(c.agentId)}
              className={cn(
                "inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-caption font-medium",
                c.isCrossSpaceGuest
                  ? "border-[var(--eh-guest-border)] bg-[var(--eh-guest-bg)] text-[var(--eh-guest-ink)]"
                  : "border-[var(--eh-border)] bg-[var(--eh-surface-raised)] text-[var(--eh-text)]",
              )}
            >
              <span>{c.isCrossSpaceGuest ? `${c.name} · Guest` : c.name}</span>
              <Icon name="x" className="h-3 w-3" aria-hidden="true" />
            </button>
          ))}
        </div>
      )}

      {selected.length > 0 && (
        <div className="flex flex-col gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-2.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-caption font-medium text-[var(--eh-text-muted)]">Mode on join</span>
            <SegmentedControl
              aria-label="Mode on join"
              size="sm"
              value={joinMode}
              onChange={(m) => setJoinMode(m)}
              options={CANONICAL_MODE_OPTIONS}
            />
          </div>
          {selectedSameSpace.length > 0 && (
            <div className="flex items-center justify-between gap-2 border-t border-[var(--eh-border-subtle)] pt-2">
              <div className="min-w-0">
                <div className="text-caption font-medium text-[var(--eh-text)]">Share past messages ({resolvedSpace})</div>
                <div className="text-micro text-[var(--eh-text-faint)]">ON by default for same-space teammates.</div>
              </div>
              <Switch
                checked={selectedSameSpace.every((c) => shareFor(c))}
                aria-label="Share past messages for same-space teammates"
                onCheckedChange={(checked) =>
                  setShareOverrides((prev) => {
                    const next = { ...prev };
                    for (const c of selectedSameSpace) next[c.agentId] = checked;
                    return next;
                  })
                }
              />
            </div>
          )}
          {selectedGuests.length > 0 && (
            <div className="flex items-center justify-between gap-2 border-t border-[var(--eh-border-subtle)] pt-2">
              <div className="min-w-0">
                <div className="text-caption font-medium text-[var(--eh-text)]">Share past messages (Guests)</div>
                <div className="text-micro text-[var(--eh-text-faint)]">Guest — isolated to this group</div>
              </div>
              <Switch
                checked={selectedGuests.every((c) => shareFor(c))}
                aria-label="Share past messages for cross-space guests"
                onCheckedChange={(checked) =>
                  setShareOverrides((prev) => {
                    const next = { ...prev };
                    for (const c of selectedGuests) next[c.agentId] = checked;
                    return next;
                  })
                }
              />
            </div>
          )}
        </div>
      )}

      <div className="flex max-h-[260px] flex-col gap-2 overflow-y-auto">
        <div>
          <div className="px-2 pb-1 text-micro font-semibold text-[var(--eh-text-faint)]">In this space · {resolvedSpace}</div>
          {inGroupSameSpace.map((c) => renderRow(c, true))}
          {sameSpace.map((c) => renderRow(c, false))}
          {!loading && inGroupSameSpace.length === 0 && sameSpace.length === 0 && (
            <div className="px-2 py-2 text-caption text-[var(--eh-text-faint)]">No matching teammates in {resolvedSpace}.</div>
          )}
        </div>

        {guests.length > 0 && (
          <div data-testid="desktop-add-members-guests" className="border-t border-[var(--eh-border-subtle)] pt-2">
            <div className="flex items-center justify-between px-2 pb-1 text-micro font-semibold text-[var(--eh-text-faint)]">
              <span>Other spaces · Joins as Guest</span>
              <span>Isolated</span>
            </div>
            {guests.map((c) => renderRow(c, false))}
          </div>
        )}
      </div>

      {selectedGuests.length > 0 && (
        <div
          data-testid="desktop-add-members-guest-notice"
          className="flex items-start gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-lead-border)] bg-[var(--eh-lead-bg)] px-2.5 py-2 text-caption text-[var(--eh-lead-ink)]"
        >
          <Icon name="shield" className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
          <span>Guest — isolated to this group. Cannot read {resolvedSpace}&apos;s memory.</span>
        </div>
      )}
    </div>
  );
}
