import {
  Fragment,
  Suspense,
  lazy,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
} from "react";
import type { MentionCandidatesResponse, RoomMentionCandidate } from "@/api/types.ts";
import {
  CastTile,
  Icon,
  MENTION_CHIP_PALETTE,
  cn,
  mentionTagColor,
  useTheme,
  useToast,
  type MentionChipRole,
  type MentionPresence,
} from "@/design-system/index.ts";
const LazyAddExternalPeopleDialog = lazy(() =>
  import("@/features/shell/ChannelDialogs.tsx").then((m) => ({ default: m.AddExternalPeopleDialog })),
);
import { useAgentsPluginEnabled, useAgentsRuntime } from "@/plugins/agents/agentsRouteIds.ts";
import { useComposerMentionProviders } from "@/plugins/contributionSockets.tsx";
import {
  AGENT_MODE_LABEL,
  activeMention,
  channelIcon,
  isBoundedScope,
  mentionNames,
  normalizeAgentMode,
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
import { modeBadgeLabel } from "./groupInfoModel.ts";
import {
  RTL_RE,
  findMentionSpans,
  formatMentionToken,
  hitMentionBackward,
  hitMentionForward,
  mentionDirection,
  normalizeMentionKey,
  snapSelectionOutsideMentions,
  stripMentionMarks,
  tidyMentionText,
  type MentionTagEntry,
} from "./mentionTags.ts";

let measureCanvas: HTMLCanvasElement | null = null;
function measureTextFits(el: HTMLTextAreaElement | null, name: string): boolean {
  if (!el || el.clientWidth <= 0 || typeof document === "undefined") return name.length < 25;
  const ctx = (measureCanvas ??= document.createElement("canvas")).getContext?.("2d");
  if (!ctx) return name.length < 25;
  const style = window.getComputedStyle(el);
  ctx.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
  const padLeft = Number.parseFloat(style.paddingLeft) || 0;
  const padRight = Number.parseFloat(style.paddingRight) || 0;
  return ctx.measureText(`@${name}`).width <= el.clientWidth - padLeft - padRight - 2;
}

export interface MentionProfile {
  id: string;
  name: string;
  kind: "agent" | "person";
  role: MentionChipRole;
  detail: string;
  presence: MentionPresence;
  dmRoomId: number | null;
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
 * outside…`. Mentions in the draft show inline in the agent's mention color with no chip row, atomic single-Backspace
 * removal, and caret snapping outside tag interiors.
 */
export function useComposerMentions({ roomId, draft, setDraft, textareaRef }: Options) {
  const { scheme } = useTheme();
  const { pushToast } = useToast();
  const store = useWorkspaceStoreApi();
  const agentsEnabled = useAgentsPluginEnabled();
  const agentsRuntime = useAgentsRuntime();
  const mentionProviders = useComposerMentionProviders();
  const mentionsAllowed = agentsEnabled || mentionProviders.length > 0;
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
  const [hatching, setHatching] = useState(false);
  const [serverCandidates, setServerCandidates] = useState<MentionCandidatesResponse | null>(null);
  const [addedProfiles, setAddedProfiles] = useState<RoomMentionCandidate[]>([]);
  const prevSelRef = useRef<[number, number] | null>(null);
  const autoSpacePosRef = useRef<number | null>(null);
  const lastActionRef = useRef<"init" | "type" | "pick" | "move" | "del" | "esc">("init");
  const lastPointerTsRef = useRef(-999);
  const mutingRef = useRef(false);
  const composingRef = useRef(false);
  const announceSeqRef = useRef(0);
  const [announcement, setAnnouncement] = useState("");
  const announce = (msg: string) => {
    announceSeqRef.current += 1;
    // Append a zero-width toggle only when repeating identical text so live regions re-announce reliably.
    setAnnouncement(announceSeqRef.current % 2 === 0 ? `${msg}\u200B` : msg);
  };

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
    const q = at.query.trim().toLowerCase();
    const match = (s: string) => !q || (/\s/.test(q) ? s.toLowerCase().startsWith(q) : s.toLowerCase().includes(q));
    const inRoster = new Set(roster.map((r) => r.agent));
    const out: MentionCandidate[] = [];
    for (const r of roster) {
      const label = rosterName(r, agents);
      if (match(label) || match(r.agent)) {
        out.push({
          key: `a-${r.agent}`,
          label,
          detail: AGENT_MODE_LABEL[normalizeAgentMode(r.mode)] ?? "Agent",
          kind: "agent",
          agentId: r.agent,
        });
      }
    }
    for (const p of people) {
      const label = p.name?.trim() || p.address;
      if (match(label) || match(p.address)) {
        out.push({ key: `p-${p.id}`, label, detail: p.role === "thread_guest" ? "Guest in this thread" : "External", kind: "person" });
      }
    }
    for (const a of agents) {
      if (inRoster.has(a.id) || (!match(a.name) && !match(a.id))) continue;
      out.push({
        key: `o-${a.id}`,
        label: a.name,
        detail: bounded ? "Invite as a guest" : `Add to ${channelLabel}`,
        kind: "agent",
        outside: true,
        agentId: a.id,
      });
    }
    if (bounded && (out.length > 0 || !q)) {
      out.push({ key: "invite", label: "Invite someone outside…", detail: "Share this thread", kind: "invite" });
    }
    return out;
  }, [at, serverCandidates, roster, agents, people, channelLabel, bounded]);
  const open = mentionsAllowed && roomId !== null && at !== null;

  const names = useMemo(() => {
    const extra = [
      ...(serverCandidates?.inGroup.map((c) => c.name) ?? []),
      ...(serverCandidates?.canAdd.map((c) => c.name) ?? []),
      ...addedProfiles.map((c) => c.name),
    ];
    return [...new Set([...mentionNames(roster, agents, people), ...extra])];
  }, [roster, agents, people, serverCandidates, addedProfiles]);
  const mentionEntries = useMemo<MentionTagEntry[]>(() => {
    const out: MentionTagEntry[] = [];
    const seen = new Set<string>();
    const add = (id: string, name: string) => {
      const cleanName = name.trim();
      if (!cleanName) return;
      const key = `${id}:${normalizeMentionKey(cleanName)}`;
      if (seen.has(key)) return;
      seen.add(key);
      out.push({ id, name: cleanName });
    };
    for (const a of agents) add(a.id, a.name);
    for (const r of roster) add(r.agent, rosterName(r, agents));
    for (const p of people) add(p.address, p.name?.trim() || p.address.split("@")[0] || p.address);
    for (const c of [...(serverCandidates?.inGroup ?? []), ...(serverCandidates?.canAdd ?? []), ...addedProfiles]) {
      add(c.agentId, c.name);
    }
    return out;
  }, [agents, roster, people, serverCandidates, addedProfiles]);
  const spans = useMemo(() => findMentionSpans(draft, mentionEntries), [draft, mentionEntries]);
  const textDir = useMemo(() => mentionDirection(draft, spans), [draft, spans]);

  const profileByName = useMemo(() => {
    const map = new Map<string, MentionProfile>();
    for (const a of agents) {
      const profile: MentionProfile = {
        id: a.id,
        name: a.name,
        kind: "agent",
        role: castRoleFor({ id: a.id, name: a.name }),
        detail: a.id === MAIN_AGENT_ID ? "Orchestrator" : "Teammate",
        presence: presenceFor(a.id),
        dmRoomId: state?.agents?.find((row) => row.id === a.id)?.dmRoomId ?? a.room ?? null,
      };
      map.set(normalizeMentionKey(a.name), profile);
      const idKey = normalizeMentionKey(a.id);
      if (idKey && !map.has(idKey)) map.set(idKey, profile);
    }
    for (const r of roster) {
      const label = rosterName(r, agents);
      const key = normalizeMentionKey(label);
      const profile: MentionProfile = {
        id: r.agent,
        name: label,
        kind: "agent",
        role: castRoleFor({ id: r.agent, name: label }),
        detail: r.agent === MAIN_AGENT_ID ? "Orchestrator" : "In room",
        presence: presenceFor(r.agent),
        dmRoomId: state?.agents?.find((row) => row.id === r.agent)?.dmRoomId ?? null,
      };
      if (!map.has(key)) map.set(key, profile);
      const idKey = normalizeMentionKey(r.agent);
      if (idKey && !map.has(idKey)) map.set(idKey, profile);
    }
    for (const p of people) {
      const label = p.name?.trim() || p.address.split("@")[0] || p.address;
      map.set(normalizeMentionKey(label), {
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

  const fitsLine = (label: string) => measureTextFits(textareaRef.current, label);

  const putRange = (start: number, end: number, replacement: string): string => {
    const el = textareaRef.current;
    let ok = false;
    if (el && typeof document !== "undefined" && document.activeElement === el && typeof document.execCommand === "function") {
      el.setSelectionRange(start, end);
      mutingRef.current = true;
      try {
        ok = replacement ? document.execCommand("insertText", false, replacement) : start === end || document.execCommand("delete");
      } catch {
        ok = false;
      } finally {
        mutingRef.current = false;
      }
      if (ok) return el.value;
    }
    return `${draft.slice(0, start)}${replacement}${draft.slice(end)}`;
  };

  useEffect(() => {
    if (!draft || mentionEntries.length === 0 || composingRef.current) return;
    const el = textareaRef.current;
    const focused = typeof document !== "undefined" && el != null && document.activeElement === el;
    const curCaret = focused ? (el.selectionEnd ?? draft.length) : draft.length;
    const tidied = tidyMentionText(draft, mentionEntries, curCaret, (label) => measureTextFits(el, label));
    if (tidied.text !== draft) {
      setDraft(tidied.text);
      prevSelRef.current = [tidied.caret, tidied.caret];
      if (focused) {
        requestAnimationFrame(() => {
          textareaRef.current?.setSelectionRange(tidied.caret, tidied.caret);
        });
      }
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- intentional tidy when draft or entries change
  }, [draft, mentionEntries]);

  useEffect(() => {
    const el = textareaRef.current;
    if (!el || typeof ResizeObserver === "undefined") return undefined;
    const ro = new ResizeObserver(() => {
      if (!el.value || mentionEntries.length === 0 || composingRef.current) return;
      const focused = typeof document !== "undefined" && document.activeElement === el;
      const curCaret = focused ? (el.selectionEnd ?? el.value.length) : el.value.length;
      const tidied = tidyMentionText(el.value, mentionEntries, curCaret, (label) => measureTextFits(el, label));
      if (tidied.text !== el.value) {
        setDraft(tidied.text);
        prevSelRef.current = [tidied.caret, tidied.caret];
        if (focused) {
          requestAnimationFrame(() => {
            textareaRef.current?.setSelectionRange(tidied.caret, tidied.caret);
          });
        }
      }
    });
    ro.observe(el);
    return () => ro.disconnect();
    // eslint-disable-next-line react-hooks/exhaustive-deps -- re-observe only when entries or ref change
  }, [mentionEntries, textareaRef]);

  const track = (text: string, caret: number | null) => {
    if (!mentionsAllowed || lastActionRef.current !== "type") {
      setAt(null);
      return;
    }
    const next = caret === null ? null : activeMention(text, caret, names);
    setAt(next);
    if (next?.query !== at?.query) setIndex(0);
  };

  const openAt = (text: string, caret: number) => {
    if (!mentionsAllowed) return;
    lastActionRef.current = "type";
    const next = activeMention(text, caret, names);
    setAt(next);
    setIndex(0);
  };

  const onCompositionStart = () => {
    composingRef.current = true;
  };

  const onCompositionEnd = (el: HTMLTextAreaElement) => {
    composingRef.current = false;
    onChange(el.value, el.selectionStart);
  };

  const onChange = (rawText: string, caret: number | null) => {
    if (mutingRef.current) return;
    if (composingRef.current) {
      setDraft(rawText);
      return;
    }
    const nextCaret = caret ?? rawText.length;
    autoSpacePosRef.current = null;
    lastActionRef.current = rawText.length >= draft.length ? "type" : "del";
    const tidied = tidyMentionText(rawText, mentionEntries, nextCaret, fitsLine);
    setDraft(tidied.text);
    prevSelRef.current = [tidied.caret, tidied.caret];
    track(tidied.text, tidied.caret);
    if (tidied.text !== rawText) {
      requestAnimationFrame(() => {
        textareaRef.current?.setSelectionRange(tidied.caret, tidied.caret);
      });
    }
  };

  const snapSelection = (el: HTMLTextAreaElement) => {
    if (composingRef.current) return;
    const start = el.selectionStart;
    const end = el.selectionEnd;
    if (start === null || end === null) return;
    const dir = el.selectionDirection === "backward" || el.selectionDirection === "forward" ? el.selectionDirection : "none";
    const pointerRecent = typeof performance !== "undefined" && performance.now() - lastPointerTsRef.current < 450;
    const prevForSnap = pointerRecent ? null : prevSelRef.current;
    const snapped = snapSelectionOutsideMentions(start, end, prevForSnap, spans, dir);
    if (snapped.snapped) {
      prevSelRef.current = [snapped.start, snapped.end];
      el.setSelectionRange(snapped.start, snapped.end, dir);
      if (lastActionRef.current !== "type") setAt(null);
      return;
    }
    const prev = prevSelRef.current;
    if (!prev || prev[0] !== snapped.start || prev[1] !== snapped.end) {
      if (autoSpacePosRef.current !== snapped.end) autoSpacePosRef.current = null;
      if (lastActionRef.current !== "type" || snapped.start !== snapped.end) {
        lastActionRef.current = "move";
        setAt(null);
      }
    }
    prevSelRef.current = [snapped.start, snapped.end];
    track(el.value, snapped.end);
  };

  const onPointerDown = () => {
    lastPointerTsRef.current = typeof performance !== "undefined" ? performance.now() : 0;
  };

  const onSelect = (el: HTMLTextAreaElement) => {
    snapSelection(el);
  };

  const onMouseUp = (el: HTMLTextAreaElement) => {
    lastPointerTsRef.current = typeof performance !== "undefined" ? performance.now() : 0;
    snapSelection(el);
  };

  const onKeyUp = (el: HTMLTextAreaElement) => {
    snapSelection(el);
  };

  const onCopyCut = (e: ClipboardEvent<HTMLTextAreaElement>, kind: "copy" | "cut") => {
    const el = e.currentTarget;
    const start = el.selectionStart;
    const end = el.selectionEnd;
    if (start === null || end === null || start === end || !e.clipboardData) return;
    e.preventDefault();
    e.clipboardData.setData("text/plain", stripMentionMarks(el.value.slice(start, end)));
    if (kind === "cut") {
      const cut = putRange(start, end, "");
      const tidied = tidyMentionText(cut, mentionEntries, start, fitsLine);
      setDraft(tidied.text);
      autoSpacePosRef.current = null;
      lastActionRef.current = "del";
      prevSelRef.current = [tidied.caret, tidied.caret];
      setAt(null);
      requestAnimationFrame(() => el.setSelectionRange(tidied.caret, tidied.caret));
    }
  };

  const insert = (label: string) => {
    if (!at) return;
    const caret = textareaRef.current?.selectionStart ?? at.start + at.query.length + 1;
    const token = formatMentionToken(label, {
      keepTogether: fitsLine(label),
      rtl: RTL_RE.test(draft),
    });
    const rest = draft.slice(caret);
    const eat = rest.startsWith(" ") ? 1 : 0;
    const replacement = `${token} `;
    const rawNext = putRange(at.start, caret + eat, replacement);
    const pos = at.start + replacement.length;
    const tidied = tidyMentionText(rawNext, mentionEntries, pos, fitsLine);
    setDraft(tidied.text);
    setAt(null);
    lastActionRef.current = "pick";
    autoSpacePosRef.current = tidied.caret;
    prevSelRef.current = [tidied.caret, tidied.caret];
    announce(`${label} tagged`);
    requestAnimationFrame(() => {
      const el = textareaRef.current;
      if (!el) return;
      el.focus();
      el.setSelectionRange(tidied.caret, tidied.caret);
    });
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
    if (composingRef.current || e.nativeEvent.isComposing || e.keyCode === 229) return false;
    lastPointerTsRef.current = -999;
    if (open) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        if (candidates.length > 0) {
          const step = e.key === "ArrowDown" ? 1 : -1;
          setIndex((i) => (i + step + candidates.length) % candidates.length);
        }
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
        lastActionRef.current = "esc";
        setAt(null);
        return true;
      }
    }

    const el = e.currentTarget;
    const start = el.selectionStart;
    const end = el.selectionEnd;

    if (
      start !== null &&
      end !== null &&
      start === end &&
      autoSpacePosRef.current === start &&
      e.key.length === 1 &&
      /^[,.?!:;)]$/.test(e.key) &&
      !e.metaKey &&
      !e.ctrlKey &&
      !e.altKey &&
      draft[start - 1] === " "
    ) {
      e.preventDefault();
      const rawNext = putRange(start - 1, start, e.key);
      const tidied = tidyMentionText(rawNext, mentionEntries, start, fitsLine);
      setDraft(tidied.text);
      autoSpacePosRef.current = null;
      lastActionRef.current = "type";
      prevSelRef.current = [tidied.caret, tidied.caret];
      requestAnimationFrame(() => el.setSelectionRange(tidied.caret, tidied.caret));
      return true;
    }

    if (e.key === "Backspace" && !e.metaKey && !e.ctrlKey && start !== null && end !== null && start === end && start > 0) {
      const hit = hitMentionBackward(draft, start, spans);
      if (hit) {
        e.preventDefault();
        let cutEnd = start;
        if ((hit.start === 0 || draft[hit.start - 1] === " ") && draft[cutEnd] === " ") cutEnd += 1;
        const cutText = putRange(hit.start, cutEnd, "");
        const tidied = tidyMentionText(cutText, mentionEntries, hit.start, fitsLine);
        setDraft(tidied.text);
        autoSpacePosRef.current = null;
        lastActionRef.current = "del";
        prevSelRef.current = [tidied.caret, tidied.caret];
        setAt(null);
        announce(`${hit.entry.name} removed`);
        requestAnimationFrame(() => el.setSelectionRange(tidied.caret, tidied.caret));
        return true;
      }
    }

    if (e.key === "Delete" && !e.metaKey && !e.ctrlKey && start !== null && end !== null && start === end) {
      const hit = hitMentionForward(start, spans);
      if (hit) {
        e.preventDefault();
        let endPos = draft[hit.end] === " " ? hit.end + 1 : hit.end;
        if ((hit.start === 0 || draft[hit.start - 1] === " ") && draft[endPos] === " ") endPos += 1;
        const cutText = putRange(hit.start, endPos, "");
        const tidied = tidyMentionText(cutText, mentionEntries, hit.start, fitsLine);
        setDraft(tidied.text);
        autoSpacePosRef.current = null;
        lastActionRef.current = "del";
        prevSelRef.current = [tidied.caret, tidied.caret];
        setAt(null);
        announce(`${hit.entry.name} removed`);
        requestAnimationFrame(() => el.setSelectionRange(tidied.caret, tidied.caret));
        return true;
      }
    }

    if (
      (e.key === "ArrowLeft" || e.key === "ArrowRight") &&
      !e.altKey &&
      !e.metaKey &&
      !e.ctrlKey &&
      !e.shiftKey &&
      start !== null &&
      end !== null &&
      start === end
    ) {
      const forward = (e.key === "ArrowRight") !== (textDir === "rtl");
      const hit = spans.find((g) => (forward ? g.start === start : g.end === start));
      if (hit) {
        e.preventDefault();
        const nextPos = forward ? hit.end : hit.start;
        lastActionRef.current = "move";
        prevSelRef.current = [nextPos, nextPos];
        el.setSelectionRange(nextPos, nextPos);
        track(draft, nextPos);
        return true;
      }
    }

    return false;
  };

  const popup: ReactNode = open ? (
    <div
      id="composer-mention-listbox"
      role="listbox"
      aria-label="Mention someone"
      data-testid="mention-typeahead"
      className="eh-typeahead-enter absolute right-3 bottom-full left-3 z-30 mb-2 max-h-[260px] overflow-y-auto rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-1 pb-0 shadow-[var(--eh-shadow-lg)]"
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
              id={`composer-mention-opt-${i}`}
              type="button"
              role="option"
              aria-selected={selected}
              data-testid={`mention-option-${c.key}`}
              onMouseDown={(e) => e.preventDefault()}
              onMouseEnter={() => setIndex(i)}
              onClick={() => choose(c)}
              style={selected && c.kind !== "invite" ? { backgroundColor: tone.fill, color: tone.ink } : undefined}
              className={cn(
                "flex h-8 w-full items-center gap-2.5 rounded-[var(--eh-radius-row)] px-2 text-left transition-colors duration-[90ms]",
                selected ? "font-medium text-[var(--eh-text)]" : "text-[var(--eh-text-muted)] hover:bg-[var(--eh-nav-hover)]",
              )}
            >
              {c.kind === "invite" ? (
                <Icon name="user-plus" className="h-4 w-4 shrink-0 text-[var(--eh-text-muted)]" />
              ) : agentsRuntime ? (
                <agentsRuntime.MentionAvatar
                  role={role}
                  name={c.label}
                  size={20}
                  presence={c.kind === "agent" ? presenceFor(c.agentId) : undefined}
                />
              ) : (
                <CastTile role={role === "human" ? "lead" : role} name={c.label} size={20} radius={10} />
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
      <div className="sticky bottom-0 mt-1 border-t border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] py-1">
        <button
          type="button"
          data-testid="mention-new-bot-btn"
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => {
            setAt(null);
            setHatching(true);
          }}
          className="flex h-8 w-full items-center gap-2 rounded-[var(--eh-radius-row)] px-2 text-left text-list font-medium text-[var(--eh-text)] hover:bg-[var(--eh-nav-hover)]"
        >
          <Icon name="plus" className="h-3.5 w-3.5 shrink-0" />
          <span>New bot</span>
        </button>
      </div>
    </div>
  ) : null;

  const mirror: ReactNode = useMemo(() => {
    if (spans.length === 0) return `${draft}\u200B`;
    const parts: ReactNode[] = [];
    let cursor = 0;
    for (const span of spans) {
      if (span.start > cursor) parts.push(draft.slice(cursor, span.start));
      const profile = profileByName.get(normalizeMentionKey(span.entry.name));
      const role: MentionChipRole = profile?.role ?? castRoleFor({ id: span.entry.name, name: span.entry.name });
      parts.push(
        <span
          key={`tag-${span.start}`}
          data-testid="composer-inline-mention"
          data-role={role}
          style={{ color: mentionTagColor(role, scheme) }}
        >
          {draft.slice(span.start, span.end)}
        </span>,
      );
      cursor = span.end;
    }
    if (cursor < draft.length) parts.push(draft.slice(cursor));
    parts.push("\u200B");
    return <Fragment>{parts}</Fragment>;
  }, [draft, spans, profileByName, scheme]);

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
    roomId !== null && asking && agentsRuntime ? (
      <agentsRuntime.AddTeammateAsk
        name={asking.label}
        role={castRoleFor({ id: asking.agentId ?? asking.label, name: asking.label })}
        channelLabel={bounded ? null : channelLabel}
        onOnce={() => setAsking(null)}
        onAdd={addAsking}
      />
    ) : null;

  const dialogs: ReactNode = (
    <>
      {roomId !== null && inviting && (
        <Suspense fallback={null}>
          <LazyAddExternalPeopleDialog open={inviting} onOpenChange={setInviting} roomId={roomId} />
        </Suspense>
      )}
      {hatching && agentsRuntime && (
        <agentsRuntime.HatchBotDialog
          open={hatching}
          onOpenChange={setHatching}
          roomId={roomId}
          onNavigate={(route) => store.getState().navigate(route)}
        />
      )}
    </>
  );

  const canMention = mentionsAllowed && roomId !== null && (agents.length > 0 || roster.length > 0);

  return {
    open,
    activeIndex: index,
    announcement,
    track,
    openAt,
    onChange,
    onSelect,
    onPointerDown,
    onMouseUp,
    onKeyUp,
    onCompositionStart,
    onCompositionEnd,
    onCopyCut,
    onKeyDown,
    popup,
    mirror,
    textDir,
    dialogs,
    ask,
    canMention,
    close: () => {
      lastActionRef.current = "esc";
      setAt(null);
    },
  };
}

/** The names `@` turns into chips in a Scope's messages, and which of them are Agents (for `replying to @…`). */
export function useMentionNames(roomId: number | null | undefined): { names: string[]; agentNames: string[] } {
  const state = useWorkspace((s) => s.state);
  return useMemo(() => {
    const room = roomId == null ? undefined : state?.rooms?.find((r) => r.id === roomId);
    const mainRoom = listSidebarRooms(state?.rooms ?? [], state?.agents).mainRoom?.id ?? 1;
    const agents = spaceAgents(state, mainRoom);
    const roster = roomRoster(room);
    const ids = [...agents.map((a) => a.id), ...roster.map((r) => r.agent)].filter((id) => id && !id.includes("@"));
    const names = [...new Set([...mentionNames(roster, agents, room?.externalConnections ?? []), ...ids])];
    return { names, agentNames: [...new Set([...agents.map((a) => a.name), ...ids])] };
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
      const profile: MentionProfile = {
        id: a.id,
        name: a.name,
        kind: "agent",
        role: castRoleFor({ id: a.id, name: a.name }),
        detail: a.id === MAIN_AGENT_ID ? "Orchestrator" : "Teammate",
        presence: presenceFor(a.id),
        dmRoomId: state?.agents?.find((row) => row.id === a.id)?.dmRoomId ?? a.room ?? null,
      };
      map.set(normalizeMentionKey(a.name), profile);
      const idKey = normalizeMentionKey(a.id);
      if (idKey && !map.has(idKey)) map.set(idKey, profile);
    }
    for (const r of roster) {
      const label = rosterName(r, agents);
      const key = normalizeMentionKey(label);
      const profile: MentionProfile = {
        id: r.agent,
        name: label,
        kind: "agent",
        role: castRoleFor({ id: r.agent, name: label }),
        detail: r.agent === MAIN_AGENT_ID ? "Orchestrator" : "In room",
        presence: presenceFor(r.agent),
        dmRoomId: state?.agents?.find((row) => row.id === r.agent)?.dmRoomId ?? null,
      };
      if (!map.has(key)) map.set(key, profile);
      const idKey = normalizeMentionKey(r.agent);
      if (idKey && !map.has(idKey)) map.set(idKey, profile);
    }
    for (const p of people) {
      const label = p.name?.trim() || p.address.split("@")[0] || p.address;
      map.set(normalizeMentionKey(label), {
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
