import { useCallback, useEffect, useMemo, useState } from "react";
import type { GroupInfoResponse, GroupMemberMutationResponse } from "@/api/types.ts";
import { Button, CastTile, Icon, IconButton, Textarea, cn, useToast } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { useScopeActions } from "@/features/shell/useScopeActions.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { fireAndForget } from "@/features/phase3Data.ts";
import { availabilityDotColor } from "../groupInfoModel.ts";
import { AddMembersPopover } from "./AddMembersPopover.tsx";
import { CARD, GuestBadge, LeadBadge, MODE_CLS, ModeBadge, ROW, ROW_HOVER, buildPreviewGroupInfo } from "./infoParts.tsx";
import { MemberParticipationPopover } from "./MemberParticipationPopover.tsx";
import { openRoomSidebarAgentInfo, openRoomSidebarTab, setRoomSidebarOpen } from "./roomSidebarStore.ts";

export interface GroupInfoInspectorProps {
  roomId: number;
  roomName: string;
}

/** W13.5L/D Desktop Group Info Inspector (lazy-loaded inside `RoomRightSidebar`). */
export function GroupInfoInspector({ roomId, roomName }: GroupInfoInspectorProps) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const state = useWorkspace((s) => s.state);
  const spaces = useWorkspace((s) => s.spaces);
  const roomNotifs = useWorkspace((s) => s.roomNotificationsByRoom[roomId]);
  const scopeActions = useScopeActions();
  const { pushToast } = useToast();

  const [info, setInfo] = useState<GroupInfoResponse | null>(null);
  const [tab, setTab] = useState<"members" | "shared" | "settings">("members");
  const [editingBrief, setEditingBrief] = useState(false);
  const [briefDraft, setBriefDraft] = useState("");
  const [savingBrief, setSavingBrief] = useState(false);
  const [addOpen, setAddOpen] = useState(false);
  const [selectedId, setSelectedId] = useState<string | null>(null);

  const isLive = connectionMode !== "preview" && client != null && typeof client.getGroupInfo === "function";
  const muted = (roomNotifs ?? state?.rooms?.find((r) => r.id === roomId)?.notifications)?.mode === "muted";
  const previewInfo = useMemo(
    () => buildPreviewGroupInfo(roomId, roomName, state, spaces, muted),
    [muted, roomId, roomName, spaces, state],
  );

  const loadInfo = useCallback(
    async (signal?: AbortSignal) => {
      if (!isLive || !client) return;
      try {
        const res = await client.getGroupInfo(roomId, signal);
        if (!signal?.aborted) setInfo(res);
      } catch {
        // Older server or aborted
      }
    },
    [client, isLive, roomId],
  );

  useEffect(() => {
    setInfo(null);
    setAddOpen(false);
    setSelectedId(null);
    if (!isLive) return undefined;
    const ctrl = new AbortController();
    loadInfo(ctrl.signal).catch(() => undefined);
    return () => ctrl.abort();
  }, [isLive, loadInfo]);

  const data = info ?? previewInfo;
  const selectedMember = selectedId ? (data.members.find((m) => m.agentId === selectedId) ?? null) : null;
  const memberWord = data.memberCount === 1 ? "member" : "members";

  const handleSaveBrief = async () => {
    const nextBrief = briefDraft.trim() || null;
    if (!isLive || !client) {
      setInfo({ ...data, groupBrief: nextBrief });
      setEditingBrief(false);
      return;
    }
    setSavingBrief(true);
    try {
      const updated = await client.patchRoom(roomId, { groupBrief: nextBrief });
      setInfo((prev) => ({ ...(prev ?? data), groupBrief: updated.groupBrief ?? null, name: updated.name }));
      setEditingBrief(false);
    } catch (err) {
      pushToast({ tone: "danger", title: "Could not save group brief", description: err instanceof Error ? err.message : "Failed" });
    } finally {
      setSavingBrief(false);
    }
  };

  const handleToggleMute = () => {
    fireAndForget(store.getState().updateRoomNotifications(roomId, { mode: data.muted ? "all" : "muted" }));
    setInfo((prev) => (prev ? { ...prev, muted: !prev.muted } : prev));
  };

  const handleMutation = (res: GroupMemberMutationResponse) => setInfo(res.group);
  const openThreads = () => openRoomSidebarTab(roomId, "threads");

  const quickActions = [
    { id: "search", label: "Search", icon: "search" as const, onClick: openThreads },
    { id: "threads", label: "Threads", icon: "message" as const, badge: data.counts.threads, onClick: openThreads },
    {
      id: "apps",
      label: "Apps",
      icon: "layout-grid" as const,
      badge: data.counts.appsTools,
      onClick: () => store.getState().navigate({ kind: "connections" }),
    },
    {
      id: "mute",
      label: data.muted ? "Muted" : "Mute",
      icon: data.muted ? ("bell-off" as const) : ("bell" as const),
      active: data.muted,
      onClick: handleToggleMute,
    },
  ];

  return (
    <div data-testid="group-info-inspector" className="flex min-h-0 flex-1 flex-col overflow-y-auto px-5 pb-6">
      <header className="flex h-[56px] shrink-0 items-center justify-between gap-2">
        <h2 className="text-header font-semibold text-[var(--eh-text)]">Group info</h2>
        <IconButton
          size="sm"
          variant="ghost"
          aria-label="Close group info"
          icon={<Icon name="x" className="h-4 w-4" />}
          onClick={() => setRoomSidebarOpen(false)}
        />
      </header>

      <div className="flex flex-col items-center gap-1.5 pt-2 pb-4 text-center">
        <div className="flex -space-x-2">
          {data.members.slice(0, 3).map((m) => (
            <span key={m.agentId} className="rounded-full shadow-[0_0_0_2px_var(--eh-bg)]">
              <CastTile role={castRoleFor({ id: m.agentId, name: m.name })} size={36} radius={12} />
            </span>
          ))}
        </div>
        <h3 className="mt-1 text-page-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">{data.name}</h3>
        <div data-testid="group-info-meta" className="text-list text-[var(--eh-text-muted)]">
          {data.spaceName} · {data.memberCount} {memberWord}
        </div>
      </div>

      {editingBrief ? (
        <div
          data-testid="desktop-group-brief-editor"
          className="mb-4 flex flex-col gap-2 rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-3"
        >
          <Textarea
            data-testid="desktop-group-brief-input"
            value={briefDraft}
            onChange={(e) => setBriefDraft(e.target.value.slice(0, 2000))}
            rows={3}
            placeholder="Describe this group's focus…"
            aria-label="Group brief"
          />
          <div className="flex justify-end gap-1.5">
            <Button size="sm" variant="ghost" onClick={() => setEditingBrief(false)}>
              Cancel
            </Button>
            <Button
              size="sm"
              variant="primary"
              data-testid="desktop-group-brief-save"
              disabled={savingBrief}
              onClick={() => fireAndForget(handleSaveBrief())}
            >
              {savingBrief ? "Saving…" : "Save"}
            </Button>
          </div>
        </div>
      ) : (
        <button
          type="button"
          data-testid="desktop-group-brief-btn"
          onClick={() => {
            setBriefDraft(data.groupBrief ?? "");
            setEditingBrief(true);
          }}
          className="mb-4 flex w-full items-center justify-between gap-2 rounded-[var(--eh-radius-lg)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3.5 py-2.5 text-left hover:border-[var(--eh-border)]"
        >
          <span
            className={cn(
              "min-w-0 flex-1 truncate text-list",
              data.groupBrief ? "text-[var(--eh-text-muted)]" : "text-[var(--eh-text-faint)]",
            )}
          >
            {data.groupBrief || "Add a group brief…"}
          </span>
          <span className="shrink-0 text-caption font-semibold text-[var(--eh-text)]">Edit</span>
        </button>
      )}

      <div data-testid="desktop-group-quick-actions" className="mb-4 grid grid-cols-4 gap-2">
        {quickActions.map((a) => (
          <button
            key={a.id}
            type="button"
            data-testid={`desktop-group-action-${a.id}`}
            onClick={a.onClick}
            className={cn(
              "relative flex flex-col items-center gap-1 rounded-[var(--eh-radius-lg)] border px-2 py-2.5 text-caption font-medium",
              a.active
                ? "border-[var(--eh-border-heavy)] bg-[var(--eh-selected-bg)] text-[var(--eh-text)]"
                : "border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] text-[var(--eh-text-muted)] hover:border-[var(--eh-border)] hover:text-[var(--eh-text)]",
            )}
          >
            <Icon name={a.icon} className="h-4 w-4" aria-hidden="true" />
            <span>{a.label}</span>
            {a.badge ? (
              <span className="absolute top-1.5 right-1.5 rounded-full bg-[var(--eh-text)] px-1 text-micro font-semibold text-[var(--eh-cta-fg)] tabular-nums">
                {a.badge}
              </span>
            ) : null}
          </button>
        ))}
      </div>

      <div className="mb-3 grid grid-cols-3 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-0.5">
        {(["members", "shared", "settings"] as const).map((t) => (
          <button
            key={t}
            type="button"
            onClick={() => setTab(t)}
            className={cn(
              "h-7 rounded-full text-caption font-medium capitalize",
              tab === t
                ? "bg-[var(--eh-card-bg)] font-semibold text-[var(--eh-text)] shadow-[0_0_0_1px_var(--eh-border)]"
                : "text-[var(--eh-text-muted)]",
            )}
          >
            {t}
          </button>
        ))}
      </div>

      {addOpen && (
        <div className="mb-3">
          <AddMembersPopover roomId={roomId} spaceName={data.spaceName} onAdded={handleMutation} onClose={() => setAddOpen(false)} />
        </div>
      )}

      {selectedMember && (
        <div className="mb-3">
          <MemberParticipationPopover
            roomId={roomId}
            groupSpaceName={data.spaceName}
            member={selectedMember}
            onUpdated={handleMutation}
            onViewAgentInfo={(agentId) => openRoomSidebarAgentInfo(roomId, agentId)}
            onClose={() => setSelectedId(null)}
          />
        </div>
      )}

      {tab === "members" && (
        <section className="flex flex-col gap-2">
          <div className="flex items-center justify-between px-0.5">
            <span className="text-list font-semibold text-[var(--eh-text)]">
              {data.memberCount} {memberWord}
            </span>
            <Button size="sm" variant="secondary" data-testid="desktop-group-add-members-btn" onClick={() => setAddOpen((p) => !p)}>
              <Icon name="plus" className="h-3.5 w-3.5" aria-hidden="true" />
              Add
            </Button>
          </div>
          <div className={CARD}>
            <div className={ROW}>
              <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] text-caption font-semibold text-[var(--eh-text-muted)]">
                You
              </span>
              <div className="min-w-0 flex-1">
                <div className="font-medium text-[var(--eh-text)]">You</div>
                <div className="text-caption text-[var(--eh-text-faint)]">Owner</div>
              </div>
              <span className={MODE_CLS}>Owner</span>
            </div>
            {data.members.map((m) => (
              <button
                key={m.agentId}
                type="button"
                data-testid={`desktop-group-member-${m.agentId}`}
                onClick={() => setSelectedId((c) => (c === m.agentId ? null : m.agentId))}
                className={cn(ROW_HOVER, "border-t border-[var(--eh-border-subtle)]")}
              >
                <span className="relative shrink-0">
                  <CastTile role={castRoleFor({ id: m.agentId, name: m.name })} size={32} radius={10} />
                  <span
                    aria-hidden="true"
                    className="absolute -right-0.5 -bottom-0.5 h-2.5 w-2.5 rounded-full border-2 border-[var(--eh-card-bg)]"
                    style={{ backgroundColor: availabilityDotColor(m.availabilityStatus) }}
                  />
                </span>
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-1.5">
                    <span className="truncate font-medium text-[var(--eh-text)]">{m.name}</span>
                    {m.isGuest && <GuestBadge />}
                  </div>
                  <div className="truncate text-caption text-[var(--eh-text-faint)]">
                    {m.isGuest
                      ? `${[m.role, m.homeSpaceName].filter(Boolean).join(" · ")} · isolated`
                      : m.role || (!m.sharePastMessages ? "From join onward" : "Teammate")}
                  </div>
                </div>
                <div className="flex shrink-0 items-center gap-1">
                  {m.isLead && <LeadBadge />}
                  <ModeBadge mode={m.mode} />
                </div>
                <Icon name="chevron-right" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
              </button>
            ))}
          </div>
        </section>
      )}

      {tab === "shared" && (
        <div className={CARD}>
          {(
            [
              ["Threads", data.counts.threads, "git-branch"],
              ["Apps & tools", data.counts.appsTools, "layout-grid"],
              ["Media & files", data.counts.media, "file-text"],
              ["Pinned messages", data.counts.pinned, "pin"],
            ] as const
          ).map(([label, value, icon], i) => (
            <div key={label} className={cn(ROW, i > 0 && "border-t border-[var(--eh-border-subtle)]")}>
              <Icon name={icon} className="h-4 w-4 text-[var(--eh-text-faint)]" aria-hidden="true" />
              <span className="flex-1 text-[var(--eh-text)]">{label}</span>
              <span className="text-[var(--eh-text-muted)] tabular-nums">{value}</span>
            </div>
          ))}
        </div>
      )}

      {tab === "settings" && (
        <div className={CARD}>
          <button type="button" onClick={handleToggleMute} className={ROW_HOVER}>
            <Icon name={data.muted ? "bell-off" : "bell"} className="h-4 w-4 text-[var(--eh-text-faint)]" aria-hidden="true" />
            <span className="flex-1 text-[var(--eh-text)]">Notifications</span>
            <span className="text-[var(--eh-text-muted)]">{data.muted ? "Muted" : "All"}</span>
          </button>
          <button
            type="button"
            onClick={() => fireAndForget(scopeActions.toggleStar(roomId))}
            className={cn(ROW_HOVER, "border-t border-[var(--eh-border-subtle)]")}
          >
            <Icon name="star" className="h-4 w-4 text-[var(--eh-text-faint)]" aria-hidden="true" />
            <span className="flex-1 text-[var(--eh-text)]">{data.starred ? "Starred" : "Star group"}</span>
          </button>
        </div>
      )}
    </div>
  );
}
