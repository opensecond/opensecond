import { useEffect, useMemo, useState, type KeyboardEvent, type ReactNode, type RefObject } from "react";
import type { MentionCandidatesResponse, RoomMentionCandidate } from "@/api/types.ts";
import {
  AgentMentionChip,
  Icon,
  MENTION_CHIP_PALETTE,
  MentionAvatar,
  cn,
  useTheme,
  useToast,
  type MentionChipRole,
  type MentionPresence,
} from "@/design-system/index.ts";
import { AddExternalPeopleDialog } from "@/features/shell/ChannelDialogs.tsx";
import {
  activeMention,
  channelIcon,
  isBoundedScope,
  mentionCandidates,
  mentionNames,
  roomRoster,
  rosterName,
  spaceAgents,
  type MentionCandidate,
} from "@/features/shell/channels.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { MAIN_AGENT_ID, isDirectDmRoom, listSidebarRooms } from "@/features/shell/sidebarRooms.ts";
import { useScopeActions } from "@/features/shell/useScopeActions.ts";
import { fireAndForget } from "@/features/phase3Data.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { activeAgentIds } from "@/state/liveStore.ts";
import { AddTeammateAsk } from "./AddTeammateAsk.tsx";
import { modeBadgeLabel } from "./groupInfoModel.ts";

const escapeName = (name: string) => name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

export interface MentionProfile {
  id: string;
  name: string;
  kind: "agent" | "person";
  role: MentionChipRole;
  detail: string;
  presence: MentionPresence;
  dmRoomId: number | null;
}

/** Finds a `@Name` (with optional trailing space) immediately preceding `caret` for atomic Backspace deletion. */
export function trailingMentionBeforeCaret(
  text: string,
  caret: number,
  names: readonly string[],
): { name: string; start: number; end: number; removeEnd: number } | null {
  const before = text.slice(0, caret);
  const clean = [...new Set(names.map((n) => n.trim()).filter(Boolean))].sort((a, b) => b.length - a.length);
  for (const name of clean) {
    const match = new RegExp(`(^|\\s)(@${escapeName(name)})(\\s?)$`, "i").exec(before);
    if (!match) continue;
    const leadLen = match[1]?.length ?? 0;
    const tokenStart = match.index + leadLen;
    const tokenEnd = tokenStart + (match[2]?.length ?? 0);
    return { name, start: tokenStart, end: tokenEnd, removeEnd: caret };
  }
  return null;
}

interface Options {
  roomId: number | null;
  draft: string;
  setDraft: (text: string) => void;
  textareaRef: RefObject<HTMLTextAreaElement | null>;
}

/**
 * The composer's `@mention` (ADR 0045 §6): typing `@` lists who is in the Scope (its Agents and people), then the Space's
 * other Agents (choosing one asks to add it, or invites it as a guest in a Thread), and in a Thread `Invite someone
 * outside…`. Mentions in the draft show as Warm accent-tinted chips with Eclipse-Cut avatars, `×` clear buttons, and
 * atomic Backspace editing (first press arms/selects, second deletes).
 */
export function useComposerMentions({ roomId, draft, setDraft, textareaRef }: Options) {
  const { scheme } = useTheme();
  const { pushToast } = useToast();
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const client = useWorkspace((s) => s.getClient());
  const liveState = useWorkspace((s) => s.liveState);
  const actions = useScopeActions();
  const room = roomId === null ? undefined : state?.rooms?.find((r) => r.id === roomId);
  const isDirectDm = isDirectDmRoom(room, state?.agents);
  const mainRoom = listSidebarRooms(state?.rooms ?? [], state?.agents).mainRoom?.id ?? 1;
  const agents = useMemo(() => spaceAgents(state, mainRoom), [state, mainRoom]);
  const roster = roomRoster(room);
  const people = useMemo(() => room?.externalConnections ?? [], [room?.externalConnections]);
  const bounded = room ? isBoundedScope(room) : false;
  const channelLabel = room ? `${channelIcon(room) === "hash" ? "#" : ""}${room.name}` : "this channel";

  const [at, setAt] = useState<{ start: number; query: string } | null>(null);
  const [index, setIndex] = useState(0);
  const [asking, setAsking] = useState<MentionCandidate | null>(null);
  const [inviting, setInviting] = useState(false);
  const [armedMention, setArmedMention] = useState<string | null>(null);
  const [serverCandidates, setServerCandidates] = useState<MentionCandidatesResponse | null>(null);
  const [addedProfiles, setAddedProfiles] = useState<RoomMentionCandidate[]>([]);

  const canQueryServer =
    roomId !== null && !isDirectDm && connectionMode !== "preview" && client != null && typeof client.getMentionCandidates === "function";

  useEffect(() => {
    if (!canQueryServer || at === null || roomId === null || !client) {
      setServerCandidates(null);
      return undefined;
    }
    const ctrl = new AbortController();
    const timer = setTimeout(() => {
      client
        .getMentionCandidates(roomId, at.query, ctrl.signal)
        .then((res) => {
          if (!ctrl.signal.aborted) setServerCandidates(res);
        })
        .catch(() => {
          if (!ctrl.signal.aborted) setServerCandidates(null);
        });
    }, 100);
    return () => {
      clearTimeout(timer);
      ctrl.abort();
    };
  }, [at, canQueryServer, client, roomId]);

  const busyIds = useMemo(() => {
    if (roomId === null) return new Set<string>();
    return activeAgentIds(liveState, roomId, state?.room === roomId ? state.live : null);
  }, [liveState, roomId, state?.live, state?.room]);

  const waitingIds = useMemo(() => {
    const out = new Set<string>();
    for (const appr of state?.approvals ?? []) {
      if (appr.state === "pending" && appr.agent) out.add(appr.agent);
    }
    return out;
  }, [state?.approvals]);

  const presenceFor = (agentId: string | undefined): MentionPresence => {
    if (!agentId) return "online";
    if (waitingIds.has(agentId)) return "waiting";
    if (busyIds.has(agentId) || (agentId === MAIN_AGENT_ID && busyIds.has("assistant"))) return "busy";
    return "online";
  };

  const serverCandidateByKey = useMemo(() => {
    const map = new Map<string, RoomMentionCandidate>();
    if (!serverCandidates) return map;
    for (const c of serverCandidates.inGroup) map.set(`in-${c.agentId}`, c);
    for (const c of serverCandidates.canAdd) map.set(`add-${c.agentId}`, c);
    return map;
  }, [serverCandidates]);

  const candidates = useMemo(() => {
    if (!at) return [];
    if (serverCandidates) {
      const fromIn: MentionCandidate[] = serverCandidates.inGroup.map((c) => ({
        key: `in-${c.agentId}`,
        kind: "agent",
        agentId: c.agentId,
        label: c.name,
        detail: [c.isLead ? "Lead" : null, modeBadgeLabel(c.mode), c.role].filter(Boolean).join(" · "),
        outside: false,
      }));
      const fromAdd: MentionCandidate[] = serverCandidates.canAdd.map((c) => ({
        key: `add-${c.agentId}`,
        kind: "agent",
        agentId: c.agentId,
        label: c.name,
        detail: c.isCrossSpaceGuest ? `Guest · ${c.homeSpaceName}` : [c.role, "Add to group"].filter(Boolean).join(" · "),
        outside: true,
      }));
      return [...fromIn, ...fromAdd];
    }
    return mentionCandidates({ query: at.query, roster, agents, people, channelLabel, bounded });
  }, [at, serverCandidates, roster, agents, people, channelLabel, bounded]);
  const open = roomId !== null && at !== null && candidates.length > 0;

  const names = useMemo(() => {
    const extra = [
      ...(serverCandidates?.inGroup.map((c) => c.name) ?? []),
      ...(serverCandidates?.canAdd.map((c) => c.name) ?? []),
      ...addedProfiles.map((c) => c.name),
    ];
    return [...new Set([...mentionNames(roster, agents, people), ...extra])];
  }, [roster, agents, people, serverCandidates, addedProfiles]);
  const mentioned = useMemo(() => {
    const lower = draft.toLowerCase();
    return [...new Set(names)].filter((n) => new RegExp(`(^|\\s)@${escapeName(n)}(?=$|[\\s,.!?:;])`, "i").test(lower));
  }, [draft, names]);

  const profileByName = useMemo(() => {
    const map = new Map<string, MentionProfile>();
    for (const a of agents) {
      map.set(a.name.toLowerCase(), {
        id: a.id,
        name: a.name,
        kind: "agent",
        role: castRoleFor({ id: a.id, name: a.name }),
        detail: a.id === MAIN_AGENT_ID ? "Orchestrator" : "Teammate",
        presence: presenceFor(a.id),
        dmRoomId: state?.agents?.find((row) => row.id === a.id)?.dmRoomId ?? a.room ?? null,
      });
    }
    for (const r of roster) {
      const label = rosterName(r, agents);
      if (!map.has(label.toLowerCase())) {
        map.set(label.toLowerCase(), {
          id: r.agent,
          name: label,
          kind: "agent",
          role: castRoleFor({ id: r.agent, name: label }),
          detail: r.agent === MAIN_AGENT_ID ? "Orchestrator" : "In room",
          presence: presenceFor(r.agent),
          dmRoomId: state?.agents?.find((row) => row.id === r.agent)?.dmRoomId ?? null,
        });
      }
    }
    for (const p of people) {
      const label = p.name?.trim() || p.address.split("@")[0] || p.address;
      map.set(label.toLowerCase(), {
        id: p.address,
        name: label,
        kind: "person",
        role: "human",
        detail: "Member",
        presence: "online",
        dmRoomId: null,
      });
    }
    for (const c of [...(serverCandidates?.inGroup ?? []), ...(serverCandidates?.canAdd ?? []), ...addedProfiles]) {
      if (!map.has(c.name.toLowerCase())) {
        map.set(c.name.toLowerCase(), {
          id: c.agentId,
          name: c.name,
          kind: "agent",
          role: castRoleFor({ id: c.agentId, name: c.name }),
          detail: c.isCrossSpaceGuest ? `Guest · ${c.homeSpaceName}` : c.role || "Teammate",
          presence: c.availabilityStatus === "busy" ? "busy" : c.availabilityStatus === "idle" ? "waiting" : "online",
          dmRoomId: state?.agents?.find((row) => row.id === c.agentId)?.dmRoomId ?? null,
        });
      }
    }
    return map;
    // eslint-disable-next-line react-hooks/exhaustive-deps -- presenceFor reads busyIds/waitingIds
  }, [agents, roster, people, state?.agents, busyIds, waitingIds, serverCandidates, addedProfiles]);

  const track = (text: string, caret: number | null) => {
    setArmedMention(null);
    const next = caret === null ? null : activeMention(text, caret);
    setAt(next);
    if (next?.query !== at?.query) setIndex(0);
  };

  const insert = (label: string) => {
    if (!at) return;
    const caret = textareaRef.current?.selectionStart ?? at.start + at.query.length + 1;
    const next = `${draft.slice(0, at.start)}@${label} ${draft.slice(caret)}`;
    setDraft(next);
    setAt(null);
    setArmedMention(null);
    const pos = at.start + label.length + 2;
    requestAnimationFrame(() => {
      const el = textareaRef.current;
      if (!el) return;
      el.focus();
      el.setSelectionRange(pos, pos);
    });
  };

  const removeMention = (name: string) => {
    const pattern = new RegExp(`(^|\\s)@${escapeName(name)}(?=$|[\\s,.!?:;])\\s?`, "gi");
    const next = draft
      .replace(pattern, "$1")
      .replace(/[ \t]{2,}/g, " ")
      .replace(/^\s+/, "");
    setDraft(next);
    setArmedMention(null);
    requestAnimationFrame(() => textareaRef.current?.focus());
  };

  const choose = (c: MentionCandidate) => {
    if (c.kind === "invite") {
      setAt(null);
      setInviting(true);
      return;
    }
    insert(c.label);
    const liveMeta = serverCandidateByKey.get(c.key);
    if (c.outside && liveMeta && roomId !== null && client && typeof client.addGroupMembers === "function") {
      setAddedProfiles((prev) => (prev.some((p) => p.agentId === liveMeta.agentId) ? prev : [...prev, liveMeta]));
      client
        .addGroupMembers(roomId, {
          agentId: liveMeta.agentId,
          mode: "listen",
          sharePastMessages: liveMeta.defaultSharePastMessages,
        })
        .then((res) => {
          if (res.events && res.events.length > 0) {
            store.getState().appendRoomMessages(roomId, res.events);
          }
          store
            .getState()
            .refreshRoomState(roomId)
            .catch(() => undefined);
        })
        .catch((err: unknown) => {
          pushToast({
            tone: "danger",
            title: `Could not add ${liveMeta.name}`,
            description: err instanceof Error ? err.message : "Request failed",
          });
        });
      return;
    }
    if (c.outside) setAsking(c);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>): boolean => {
    if (open) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const step = e.key === "ArrowDown" ? 1 : -1;
        setIndex((i) => (i + step + candidates.length) % candidates.length);
        return true;
      }
      if (e.key === "Enter" || e.key === "Tab") {
        e.preventDefault();
        const c = candidates[index] ?? candidates[0];
        if (c) choose(c);
        return true;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        setAt(null);
        return true;
      }
    }

    if (e.key === "Backspace") {
      const el = e.currentTarget;
      const start = el.selectionStart;
      const end = el.selectionEnd;
      if (start === null || end === null) return false;
      // Atomic deletion when an entire mention is armed/selected or immediately precedes the caret.
      if (start === end) {
        const hit = trailingMentionBeforeCaret(draft, start, names);
        if (hit) {
          e.preventDefault();
          if (armedMention && armedMention.toLowerCase() === hit.name.toLowerCase()) {
            const next = `${draft.slice(0, hit.start)}${draft.slice(hit.removeEnd)}`;
            setDraft(next);
            setArmedMention(null);
            requestAnimationFrame(() => el.setSelectionRange(hit.start, hit.start));
          } else {
            setArmedMention(hit.name);
            requestAnimationFrame(() => el.setSelectionRange(hit.start, hit.end));
          }
          return true;
        }
      } else {
        const selected = draft.slice(start, end);
        const matched = names.find((n) => `@${n}`.toLowerCase() === selected.toLowerCase());
        if (matched && armedMention?.toLowerCase() === matched.toLowerCase()) {
          e.preventDefault();
          const trailingSpace = draft[end] === " " ? 1 : 0;
          const next = `${draft.slice(0, start)}${draft.slice(end + trailingSpace)}`;
          setDraft(next);
          setArmedMention(null);
          requestAnimationFrame(() => el.setSelectionRange(start, start));
          return true;
        }
      }
      setArmedMention(null);
    } else if (armedMention && e.key !== "Shift" && e.key !== "Meta" && e.key !== "Control" && e.key !== "Alt") {
      setArmedMention(null);
    }

    return false;
  };

  const popup: ReactNode = open ? (
    <div
      role="listbox"
      aria-label="Mention someone"
      data-testid="mention-typeahead"
      className="eh-typeahead-enter absolute right-3 bottom-full left-3 z-30 mb-2 max-h-[280px] overflow-y-auto rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-1 shadow-[var(--eh-shadow-lg)]"
    >
      {candidates.map((c, i) => {
        const firstIn = serverCandidates != null && !c.outside && i === 0;
        const firstOutside = c.outside && !candidates[i - 1]?.outside;
        const liveMeta = serverCandidateByKey.get(c.key);
        const role: MentionChipRole = c.kind === "person" ? "human" : castRoleFor({ id: c.agentId ?? c.label, name: c.label });
        const tone = scheme === "dark" ? MENTION_CHIP_PALETTE[role].dark : MENTION_CHIP_PALETTE[role].light;
        const selected = i === index;
        return (
          <div key={c.key}>
            {firstIn && (
              <div
                data-testid="mention-group-in"
                className="px-2 pt-1 pb-1 text-micro font-semibold tracking-wide text-[var(--eh-text-faint)] uppercase"
              >
                In this group
              </div>
            )}
            {firstOutside && (
              <div
                data-testid="mention-group-add"
                className={cn(
                  "px-2 pt-1.5 pb-1 text-micro font-semibold tracking-wide text-[var(--eh-text-faint)] uppercase",
                  i > 0 && "mt-1 border-t border-[var(--eh-border-subtle)]",
                )}
              >
                {serverCandidates ? "Add to group" : "Other Agents"}
              </div>
            )}
            {c.kind === "invite" && <div className="my-1 border-t border-[var(--eh-border-subtle)]" />}
            <button
              type="button"
              role="option"
              aria-selected={selected}
              data-testid={`mention-option-${c.key}`}
              onMouseDown={(e) => e.preventDefault()}
              onMouseEnter={() => setIndex(i)}
              onClick={() => choose(c)}
              style={selected && c.kind !== "invite" ? { backgroundColor: tone.fill, color: tone.ink } : undefined}
              className={cn(
                "flex h-9 w-full items-center gap-2.5 rounded-[var(--eh-radius-row)] px-2 text-left transition-colors duration-[90ms]",
                selected ? "font-medium text-[var(--eh-text)]" : "text-[var(--eh-text-muted)] hover:bg-[var(--eh-nav-hover)]",
              )}
            >
              {c.kind === "invite" ? (
                <Icon name="user-plus" className="h-4 w-4 shrink-0 text-[var(--eh-text-muted)]" />
              ) : (
                <MentionAvatar role={role} name={c.label} size={20} presence={c.kind === "agent" ? presenceFor(c.agentId) : undefined} />
              )}
              <span className="min-w-0 flex-1 truncate text-list font-medium">{c.label}</span>
              {liveMeta?.isCrossSpaceGuest && (
                <span className="shrink-0 rounded-full border border-[var(--eh-guest-border)] bg-[var(--eh-guest-bg)] px-1.5 py-0.5 text-micro font-semibold text-[var(--eh-guest-ink)]">
                  Guest
                </span>
              )}
              {liveMeta?.isLead && !c.outside && (
                <span className="shrink-0 rounded-full border border-[var(--eh-lead-border)] bg-[var(--eh-lead-bg)] px-1.5 py-0.5 text-micro font-semibold text-[var(--eh-lead-ink)]">
                  Lead
                </span>
              )}
              {c.outside && liveMeta ? (
                <span className="shrink-0 rounded-full bg-[var(--eh-cta)] px-2 py-0.5 text-micro font-semibold text-[var(--eh-cta-fg)]">
                  + Add
                </span>
              ) : (
                <span className="shrink-0 truncate text-caption opacity-75">{c.detail}</span>
              )}
            </button>
          </div>
        );
      })}
    </div>
  ) : null;

  const chips: ReactNode =
    mentioned.length > 0 ? (
      <div data-testid="composer-mention-chips" className="flex flex-wrap items-center gap-1.5 px-4 pt-2.5">
        {mentioned.map((n) => {
          const profile = profileByName.get(n.toLowerCase());
          const role: MentionChipRole = profile?.role ?? castRoleFor({ id: n, name: n });
          const isArmed = armedMention?.toLowerCase() === n.toLowerCase();
          return (
            <AgentMentionChip
              key={n}
              name={n}
              role={role}
              size="composer"
              presence={profile?.presence}
              selected={isArmed}
              onRemove={() => removeMention(n)}
              data-testid="composer-mention-chip"
            />
          );
        })}
        <span className="ml-0.5 text-caption text-[var(--eh-text-faint)] tabular-nums">{mentioned.length} mentioned</span>
      </div>
    ) : null;

  const addAsking = () => {
    const agent = asking?.agentId;
    setAsking(null);
    if (!agent || roomId === null) return;
    fireAndForget(
      actions.setRoster(roomId, [
        ...roster.map((r) => ({
          agent: r.agent,
          mode: r.mode,
          lanePolicy: r.lanePolicy === "per_agent" ? ("per_agent" as const) : ("per_channel" as const),
        })),
        { agent, mode: "mention" },
      ]),
    );
  };

  const ask: ReactNode =
    roomId !== null && asking ? (
      <AddTeammateAsk
        name={asking.label}
        role={castRoleFor({ id: asking.agentId ?? asking.label, name: asking.label })}
        channelLabel={bounded ? null : channelLabel}
        onOnce={() => setAsking(null)}
        onAdd={addAsking}
      />
    ) : null;

  const dialogs: ReactNode =
    roomId === null ? null : <AddExternalPeopleDialog open={inviting} onOpenChange={setInviting} roomId={roomId} />;

  const toOptions = useMemo(() => roster.map((r) => ({ id: r.agent, label: rosterName(r, agents) })), [roster, agents]);
  const lead = state?.emberName?.name?.trim() || agents.find((a) => a.id === MAIN_AGENT_ID)?.name || "OpenSecond";
  const addressed = toOptions.find((o) => o.id !== MAIN_AGENT_ID && mentioned.some((n) => n.toLowerCase() === o.label.toLowerCase()));
  const to =
    roomId !== null && !bounded && toOptions.filter((o) => o.id !== MAIN_AGENT_ID).length > 0
      ? {
          current: addressed?.label ?? lead,
          options: [{ id: MAIN_AGENT_ID, label: lead }, ...toOptions.filter((o) => o.id !== MAIN_AGENT_ID)],
          pick: (label: string) => {
            const stripped = addressed ? draft.replace(new RegExp(`(^|\\s)@${escapeName(addressed.label)}\\s?`, "i"), "$1") : draft;
            const body = stripped.replace(/^\s+/, "");
            setDraft(label === lead ? body : `@${label} ${body}`);
            textareaRef.current?.focus();
          },
        }
      : null;

  return { open, track, onKeyDown, popup, chips, dialogs, ask, to, close: () => setAt(null) };
}

/** The names `@` turns into chips in a Scope's messages, and which of them are Agents (for `replying to @…`). */
export function useMentionNames(roomId: number | null | undefined): { names: string[]; agentNames: string[] } {
  const state = useWorkspace((s) => s.state);
  return useMemo(() => {
    const room = roomId == null ? undefined : state?.rooms?.find((r) => r.id === roomId);
    const mainRoom = listSidebarRooms(state?.rooms ?? [], state?.agents).mainRoom?.id ?? 1;
    const agents = spaceAgents(state, mainRoom);
    const roster = roomRoster(room);
    const names = mentionNames(roster, agents, room?.externalConnections ?? []);
    return { names, agentNames: agents.map((a) => a.name) };
  }, [roomId, state]);
}

/** Rich mention profiles (cast role, presence, role detail, DM target) keyed by lowercase name. */
export function useMentionProfiles(roomId: number | null | undefined): ReadonlyMap<string, MentionProfile> {
  const state = useWorkspace((s) => s.state);
  const liveState = useWorkspace((s) => s.liveState);
  return useMemo(() => {
    const room = roomId == null ? undefined : state?.rooms?.find((r) => r.id === roomId);
    const mainRoom = listSidebarRooms(state?.rooms ?? [], state?.agents).mainRoom?.id ?? 1;
    const agents = spaceAgents(state, mainRoom);
    const roster = roomRoster(room);
    const people = room?.externalConnections ?? [];
    const busyIds = roomId == null ? new Set<string>() : activeAgentIds(liveState, roomId, state?.room === roomId ? state.live : null);
    const waitingIds = new Set<string>();
    for (const appr of state?.approvals ?? []) {
      if (appr.state === "pending" && appr.agent) waitingIds.add(appr.agent);
    }
    const presenceFor = (agentId: string): MentionPresence => {
      if (waitingIds.has(agentId)) return "waiting";
      if (busyIds.has(agentId) || (agentId === MAIN_AGENT_ID && busyIds.has("assistant"))) return "busy";
      return "online";
    };
    const map = new Map<string, MentionProfile>();
    for (const a of agents) {
      map.set(a.name.toLowerCase(), {
        id: a.id,
        name: a.name,
        kind: "agent",
        role: castRoleFor({ id: a.id, name: a.name }),
        detail: a.id === MAIN_AGENT_ID ? "Orchestrator" : "Teammate",
        presence: presenceFor(a.id),
        dmRoomId: state?.agents?.find((row) => row.id === a.id)?.dmRoomId ?? a.room ?? null,
      });
    }
    for (const r of roster) {
      const label = rosterName(r, agents);
      if (!map.has(label.toLowerCase())) {
        map.set(label.toLowerCase(), {
          id: r.agent,
          name: label,
          kind: "agent",
          role: castRoleFor({ id: r.agent, name: label }),
          detail: r.agent === MAIN_AGENT_ID ? "Orchestrator" : "In room",
          presence: presenceFor(r.agent),
          dmRoomId: state?.agents?.find((row) => row.id === r.agent)?.dmRoomId ?? null,
        });
      }
    }
    for (const p of people) {
      const label = p.name?.trim() || p.address.split("@")[0] || p.address;
      map.set(label.toLowerCase(), {
        id: p.address,
        name: label,
        kind: "person",
        role: "human",
        detail: "Member",
        presence: "online",
        dmRoomId: null,
      });
    }
    return map;
  }, [liveState, roomId, state]);
}
