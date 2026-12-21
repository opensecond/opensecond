import { useMemo, useState, type KeyboardEvent, type ReactNode, type RefObject } from "react";
import { Icon, LivingEmberMark, cn } from "@/design-system/index.ts";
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
import { MAIN_AGENT_ID, listSidebarRooms } from "@/features/shell/sidebarRooms.ts";
import { useScopeActions } from "@/features/shell/useScopeActions.ts";
import { fireAndForget } from "@/features/phase3Data.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { AddTeammateAsk } from "./AddTeammateAsk.tsx";

const escapeName = (name: string) => name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

interface Options {
  roomId: number | null;
  draft: string;
  setDraft: (text: string) => void;
  textareaRef: RefObject<HTMLTextAreaElement | null>;
}

/**
 * The composer's `@mention` (ADR 0045 §6): typing `@` lists who is in the Scope (its Agents and people), then the Space's
 * other Agents (choosing one asks to add it, or invites it as a guest in a Thread), and in a Thread `Invite someone
 * outside…`. Mentions in the draft show as chips above it.
 */
export function useComposerMentions({ roomId, draft, setDraft, textareaRef }: Options) {
  const state = useWorkspace((s) => s.state);
  const actions = useScopeActions();
  const room = roomId === null ? undefined : state?.rooms?.find((r) => r.id === roomId);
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

  const candidates = useMemo(
    () => (at ? mentionCandidates({ query: at.query, roster, agents, people, channelLabel, bounded }) : []),
    [at, roster, agents, people, channelLabel, bounded],
  );
  const open = roomId !== null && at !== null && candidates.length > 0;

  const track = (text: string, caret: number | null) => {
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
    const pos = at.start + label.length + 2;
    requestAnimationFrame(() => {
      const el = textareaRef.current;
      if (!el) return;
      el.focus();
      el.setSelectionRange(pos, pos);
    });
  };

  const choose = (c: MentionCandidate) => {
    if (c.kind === "invite") {
      setAt(null);
      setInviting(true);
      return;
    }
    insert(c.label);
    if (c.outside) setAsking(c);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>): boolean => {
    if (!open) return false;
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
    return false;
  };

  const names = useMemo(() => mentionNames(roster, agents, people), [roster, agents, people]);
  const mentioned = useMemo(() => {
    const lower = draft.toLowerCase();
    return [...new Set(names)].filter((n) =>
      new RegExp(`(^|\\s)@${n.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}(?=$|[\\s,.!?:;])`, "i").test(lower),
    );
  }, [draft, names]);

  const popup: ReactNode = open ? (
    <div
      role="listbox"
      aria-label="Mention someone"
      data-testid="mention-typeahead"
      className="absolute right-3 bottom-full left-3 z-30 mb-2 max-h-[280px] overflow-y-auto rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-1 shadow-[var(--eh-shadow-lg)]"
    >
      {candidates.map((c, i) => {
        const firstOutside = c.outside && !candidates[i - 1]?.outside;
        return (
          <div key={c.key}>
            {firstOutside && (
              <div className="mt-1 border-t border-[var(--eh-border-subtle)] px-2 pt-1.5 pb-1 text-micro text-[var(--eh-text-faint)]">
                Other Agents
              </div>
            )}
            {c.kind === "invite" && <div className="my-1 border-t border-[var(--eh-border-subtle)]" />}
            <button
              type="button"
              role="option"
              aria-selected={i === index}
              data-testid={`mention-option-${c.key}`}
              onMouseDown={(e) => e.preventDefault()}
              onMouseEnter={() => setIndex(i)}
              onClick={() => choose(c)}
              className={cn(
                "flex h-9 w-full items-center gap-2.5 rounded-[var(--eh-radius-row)] px-2 text-left",
                i === index ? "bg-[var(--eh-nav-hover)] text-[var(--eh-text)]" : "text-[var(--eh-text-muted)]",
              )}
            >
              {c.kind === "invite" ? (
                <Icon name="user-plus" className="h-4 w-4 shrink-0 text-[var(--eh-text-muted)]" />
              ) : c.kind === "person" ? (
                <Icon name="user" className="h-4 w-4 shrink-0 text-[var(--eh-text-muted)]" />
              ) : c.agentId === "main" ? (
                <LivingEmberMark size={16} state="idle" />
              ) : (
                <span className="inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-full bg-[var(--eh-control-fill)] text-micro font-semibold">
                  {c.label.slice(0, 1).toUpperCase()}
                </span>
              )}
              <span className="min-w-0 flex-1 truncate text-list font-medium">{c.label}</span>
              <span className="shrink-0 truncate text-caption text-[var(--eh-text-muted)]">{c.detail}</span>
            </button>
          </div>
        );
      })}
    </div>
  ) : null;

  const chips: ReactNode =
    mentioned.length > 0 ? (
      <div data-testid="composer-mention-chips" className="flex flex-wrap items-center gap-1.5 px-4 pt-2.5">
        <Icon name="at-sign" className="h-3.5 w-3.5 text-[var(--eh-text-faint)]" aria-hidden="true" />
        {mentioned.map((n) => (
          <span
            key={n}
            data-testid="composer-mention-chip"
            className="inline-flex h-6 items-center rounded-full bg-[var(--eh-selected-bg)] px-2 text-caption font-medium text-[var(--eh-text)]"
          >
            @{n}
          </span>
        ))}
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

  // W4.3: the ask sits in line above the composer, not in a window over the chat.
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

  // "To:" (W4.3): who answers next in a chat with several teammates; picking one @mentions it at the start of the draft.
  const toOptions = useMemo(() => roster.map((r) => ({ id: r.agent, label: rosterName(r, agents) })), [roster, agents]);
  const lead = state?.emberName?.name?.trim() || agents.find((a) => a.id === MAIN_AGENT_ID)?.name || "OpenSecond";
  const addressed = toOptions.find((o) => o.id !== MAIN_AGENT_ID && mentioned.some((n) => n.toLowerCase() === o.label.toLowerCase()));
  const to =
    roomId !== null && !bounded && toOptions.filter((o) => o.id !== MAIN_AGENT_ID).length > 0
      ? {
          current: addressed?.label ?? lead,
          options: [{ id: MAIN_AGENT_ID, label: lead }, ...toOptions.filter((o) => o.id !== MAIN_AGENT_ID)],
          pick: (label: string) => {
            // Drop an @ to whoever was addressed before, then address the new one (the Lead needs none).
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
