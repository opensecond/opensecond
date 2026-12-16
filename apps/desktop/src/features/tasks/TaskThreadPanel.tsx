import { useEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import type { ChatMsg, Issue, Live, MessageTrace, NodeCard, NodeLink, RunnerSession, TaskArtifact, TaskMoment } from "@/api/types.ts";
import { ActivityLoader, Badge, Button, Icon, LivingEmberMark, Markdown, cn, useToast } from "@/design-system/index.ts";
import { LiveTurnView } from "@/features/chat/LiveTurnView.tsx";
import { assistantName } from "@/features/shell/channels.ts";
import { useMentionNames } from "@/features/chat/useComposerMentions.tsx";
import { TraceStepsList, formatTraceSummary } from "@/features/chat/TraceStepsList.tsx";
import { PREVIEW_SESSION_TRANSCRIPTS, fireAndForget, formatRelativeTime, usePhase3Client } from "@/features/phase3Data.ts";
import { SessionTranscriptView, sessionTone } from "@/features/sessions/SessionTranscriptView.tsx";
import {
  createInitialSessionState,
  followSessionLive,
  reduceSessionStream,
  type LiveSessionState,
} from "@/features/sessions/sessionStream.ts";
import { createLiveStore } from "@/state/liveStore.ts";
import { RoundTag, useArtifactBlob } from "./MediaGallery.tsx";
import { type ResultRound, roundCount, roundOfMoment } from "./resultRounds.ts";
import { PREVIEW_MESSAGES_BY_ROOM } from "@/state/previewFixtures.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export interface TaskThreadPanelProps {
  taskKey: string;
  threadRoomId: number | null;
  /** The task's runs on devices, each shown as an activity block where it started. */
  linkedSessions: RunnerSession[];
  /** The run the composer answers, when one was picked with its Reply. */
  replyTo: string | null;
  onReplyTo: (sessionId: string | null) => void;
  localThreadMessages: ChatMsg[];
  history: readonly TaskMoment[];
  /** The task's result rounds: a line that published one shows it as a pill that opens it in the gallery. */
  rounds?: readonly ResultRound[];
  onFocusRound?: (round: number) => void;
  artifacts: readonly TaskArtifact[];
  subtasks: readonly Issue[];
  renderArtifact: (artifact: TaskArtifact) => ReactNode;
  onTaskRefresh: () => void;
  onContextLoaded?: (card: NodeCard | null, links: NodeLink[]) => void;
  /** The assistant's latest message in the thread, for the page's result card. */
  onLatestReply?: (message: ChatMsg | null) => void;
  onOpenExternal: (url: string) => void;
  /** The conversation grew (a message, or more of a streaming answer): the page follows it to the end. */
  onTimelineGrow?: () => void;
}

function isRoomLiveTurn(v: unknown): v is Live {
  return Boolean(v && typeof v === "object" && typeof (v as Live).text === "string");
}

/**
 * The thread's messages with the page's own bubbles after them: a bubble not yet given its server id (negative) is dropped
 * once the server's copy of the same words arrives, so a sent message never shows twice.
 */
export function mergeLocalBubbles(server: ChatMsg[], local: ChatMsg[]): ChatMsg[] {
  const pending = local.filter((m) => {
    if (m.id >= 0 || !m.mine) return true;
    const sentAt = m.at ? Date.parse(m.at) : 0;
    return !server.some((x) => x.mine && x.text.trim() === m.text.trim() && (!x.at || Date.parse(x.at) >= sentAt - 10_000));
  });
  return mergeById(server, pending);
}

/** The preview's answer, streamed word by word, so the task chat can be seen working without a server. */
const PREVIEW_TASK_ANSWER =
  "On it. I posted your note into this task's conversation and picked up from the last step:\n\n- **Checked** the open run's output\n- **Next:** re-run the layout checks and attach the report here";

function mergeById(base: ChatMsg[], extra: ChatMsg[]): ChatMsg[] {
  const seen = new Set(base.map((m) => m.id));
  const out = [...base];
  for (const m of extra) {
    if (!seen.has(m.id)) {
      seen.add(m.id);
      out.push(m);
    }
  }
  return out;
}

function InlineTurnTrace({
  msg,
  isPreview,
  onOpenSession,
}: {
  msg: ChatMsg;
  isPreview: boolean;
  onOpenSession: (sessionId: string) => void;
}) {
  const client = usePhase3Client();
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [trace, setTrace] = useState<MessageTrace | null>(null);
  const [err, setErr] = useState<string | null>(null);

  if (!msg.trace) return null;

  const toggle = async () => {
    const next = !open;
    setOpen(next);
    if (!next || trace || loading) return;
    if (!client || isPreview) {
      setTrace({
        message: msg.id,
        summary: msg.trace!,
        steps: [
          { id: `${msg.id}-1`, kind: "read", label: "Inspect active task thread context", status: "done" },
          { id: `${msg.id}-2`, kind: "edit", label: "Apply turn updates & verify checks", status: "done" },
        ],
      });
      return;
    }
    setLoading(true);
    setErr(null);
    try {
      const loaded = await client.messageTrace(msg.id);
      setTrace(loaded);
    } catch (e: unknown) {
      setErr(e instanceof Error ? e.message : "Could not load trace");
    } finally {
      setLoading(false);
    }
  };

  return (
    <div className="mt-2 border-t border-[var(--eh-border-subtle)] pt-1.5">
      <button
        type="button"
        data-testid={`inline-turn-trace-${msg.id}`}
        aria-expanded={open}
        onClick={() => fireAndForget(toggle())}
        className="inline-flex items-center gap-1.5 rounded-[var(--eh-radius-sm)] px-1.5 py-0.5 text-caption font-medium text-[var(--eh-text-muted)] transition-colors hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
      >
        <Icon name={open ? "chevron-down" : "chevron-right"} className="h-3 w-3 shrink-0" />
        <Icon name="activity" className="h-3 w-3 shrink-0 text-[var(--eh-accent)]" />
        <span>{formatTraceSummary(msg.trace)}</span>
      </button>
      {open && (
        <div className="mt-2">
          {loading && <p className="text-caption text-[var(--eh-text-muted)]">Loading turn trace…</p>}
          {err && <p className="text-caption text-[var(--eh-danger)]">{err}</p>}
          {trace && <TraceStepsList steps={trace.steps} cut={trace.cut} sessionId={trace.session} onOpenSession={onOpenSession} />}
        </div>
      )}
    </div>
  );
}

function isRunning(status?: string | null): boolean {
  return status?.toLowerCase() === "running";
}

function stamp(at?: string | null): number {
  const ms = at ? Date.parse(at) : Number.NaN;
  return Number.isFinite(ms) ? ms : Number.NaN;
}

/** A run on a device inside the thread: a line that opens into its live transcript and tool trace. */
function RunBlock({
  session,
  defaultOpen,
  replying,
  onReply,
  onOpenExternal,
}: {
  session: RunnerSession;
  defaultOpen: boolean;
  replying: boolean;
  onReply: () => void;
  onOpenExternal: (url: string) => void;
}) {
  const store = useWorkspaceStoreApi();
  const client = usePhase3Client();
  const { pushToast } = useToast();
  const activeUrl = useWorkspace((s) => s.activeUrl);
  const accessToken = useWorkspace((s) => s.session?.accessToken ?? null);
  const isPreview = useWorkspace((s) => s.connectionMode) === "preview";
  const [open, setOpen] = useState(defaultOpen);
  const [state, setState] = useState<LiveSessionState>(() => createInitialSessionState(null, []));
  const [nowMs, setNowMs] = useState(() => Date.now());
  const headRef = useRef(session);
  headRef.current = session;

  useEffect(() => {
    if (!open) return undefined;
    const seed = PREVIEW_SESSION_TRANSCRIPTS[session.id];
    if (!client || isPreview || !activeUrl) {
      setState(createInitialSessionState(headRef.current ?? seed?.session ?? null, seed?.events ?? []));
      return undefined;
    }
    const ctrl = new AbortController();
    client
      .sessionTranscript(session.id, { after: 0 })
      .then((tr) => {
        if (ctrl.signal.aborted || !tr || !Array.isArray(tr.events)) return;
        setState(createInitialSessionState(tr.session ?? null, tr.events));
        fireAndForget(
          followSessionLive({
            baseUrl: activeUrl,
            accessToken,
            sessionId: session.id,
            after: tr.events.reduce((m, e) => Math.max(m, e.seq), 0),
            signal: ctrl.signal,
            onEvent: (evt) => setState((prev) => reduceSessionStream(prev, evt)),
          }),
        );
      })
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [accessToken, activeUrl, client, isPreview, open, session.id]);

  const head = state.head ?? session;
  const running = Boolean(("running" in head && head.running) || isRunning(head.status));
  useEffect(() => {
    if (!open || (!running && !state.thinkSince)) return undefined;
    const id = setInterval(() => setNowMs(Date.now()), 1000);
    return () => clearInterval(id);
  }, [open, running, state.thinkSince]);

  const interrupt = async () => {
    setState((prev) => ({
      ...prev,
      head: prev.head ? { ...prev.head, running: false, status: "interrupted", doing: null } : prev.head,
      streamingText: "",
      thinkingText: "",
    }));
    if (client) await client.interruptSession(session.id).catch(() => undefined);
    pushToast({ tone: "info", title: "Run interrupted" });
  };

  return (
    <div
      data-testid={`task-linked-session-${session.id}`}
      className={cn(
        "rounded-[10px] border bg-[var(--eh-surface-raised)]/40",
        replying ? "border-[var(--eh-accent)]" : "border-[var(--eh-border-subtle)]",
      )}
    >
      <div className="flex flex-wrap items-center justify-between gap-2 px-3 py-2">
        <button
          type="button"
          aria-expanded={open}
          onClick={() => setOpen((v) => !v)}
          className="inline-flex min-w-0 flex-1 items-center gap-1.5 text-left text-caption"
        >
          <Icon name={open ? "chevron-down" : "chevron-right"} className="h-3 w-3 shrink-0 text-[var(--eh-text-muted)]" />
          <Icon name="terminal" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-accent)]" />
          <span className="truncate font-medium text-[var(--eh-text)]">{session.title}</span>
          <span className="shrink-0 text-[var(--eh-text-muted)]">on {session.place || session.machine}</span>
          <Badge tone={sessionTone(head.status)} dot={running}>
            {head.status}
          </Badge>
          {session.branch && <span className="truncate font-mono text-micro text-[var(--eh-text-faint)]">{session.branch}</span>}
        </button>
        <div className="flex items-center gap-1">
          {running && (
            <Button size="sm" variant="ghost" onClick={() => fireAndForget(interrupt())}>
              Interrupt
            </Button>
          )}
          <Button size="sm" variant="ghost" data-testid={`task-run-reply-${session.id}`} onClick={onReply}>
            Reply
          </Button>
          <Button
            size="sm"
            variant="ghost"
            aria-label={`Open the full transcript of ${session.title}`}
            iconLeft={<Icon name="external-link" className="h-3 w-3" />}
            onClick={() => store.getState().navigate({ kind: "session", sessionId: session.id, transcript: true })}
          />
        </div>
      </div>
      {open && (
        <div className="border-t border-[var(--eh-border-subtle)] px-3 py-2.5">
          <SessionTranscriptView
            steps={state.steps}
            thinkingText={state.thinkingText}
            thinkSince={state.thinkSince}
            streamingText={state.streamingText}
            isRunning={running}
            activeLabel={head.doing ?? "Working…"}
            headSince={head.since}
            nowMs={nowMs}
            collapseToolGroups
            emptyText="Nothing from this run yet."
            onOpenFile={(file) => store.getState().openFileViewer(file, "modal")}
            onOpenExternal={onOpenExternal}
          />
        </div>
      )}
    </div>
  );
}

/** A result round named in the conversation: its first frames, its number and count, and whether it is the latest. */
function RoundPill({ round, onFocus }: { round: ResultRound; onFocus: (round: number) => void }) {
  return (
    <button
      type="button"
      data-testid={`task-round-pill-${round.n}`}
      aria-label={`Show Round ${round.n} in the gallery: ${roundCount(round)}${round.latest ? ", latest" : ", superseded"}`}
      onClick={() => onFocus(round.n)}
      className="mt-1.5 inline-flex h-[30px] max-w-full items-center gap-2 self-start rounded-[9px] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] pl-1 pr-1.5 text-caption font-medium text-[var(--eh-text)] hover:border-[var(--eh-outline)]"
    >
      <span className="flex pr-0.5" aria-hidden="true">
        {round.frames.slice(0, 3).map((f) => (
          <PillFrame key={f.art.id} art={f.art} />
        ))}
      </span>
      <span className="truncate">
        Round {round.n} · {roundCount(round)}
      </span>
      <RoundTag latest={round.latest} />
    </button>
  );
}

function PillFrame({ art }: { art: TaskArtifact }) {
  const src = useArtifactBlob(art.thumb ?? art.url, art.name);
  return (
    <span className="-mr-2 inline-block h-5 w-[30px] overflow-hidden rounded-[4px] border border-[var(--eh-border)] bg-[var(--eh-inset-bg)] last:mr-0">
      {src ? <img src={src} alt="" className="h-full w-full object-cover" /> : null}
    </span>
  );
}

type TimelineItem =
  | { kind: "msg"; at: number; msg: ChatMsg }
  | { kind: "run"; at: number; session: RunnerSession }
  | { kind: "moment"; at: number; moment: TaskMoment }
  | { kind: "artifact"; at: number; artifact: TaskArtifact }
  | { kind: "subtask"; at: number; sub: Issue };

/** Orders everything that happened on a task by time; a message with no time keeps its place after the one before it. */
export function buildTaskTimeline(
  messages: readonly ChatMsg[],
  sessions: readonly RunnerSession[],
  history: readonly TaskMoment[],
  artifacts: readonly TaskArtifact[],
  subtasks: readonly Issue[],
): TimelineItem[] {
  const items: TimelineItem[] = [];
  let last = 0;
  for (const msg of messages) {
    const at = stamp(msg.at);
    last = Number.isNaN(at) ? last : at;
    items.push({ kind: "msg", at: last, msg });
  }
  for (const session of sessions) items.push({ kind: "run", at: stamp(session.since ?? session.updatedAt) || 0, session });
  for (const moment of history) items.push({ kind: "moment", at: stamp(moment.at) || 0, moment });
  for (const artifact of artifacts) items.push({ kind: "artifact", at: stamp(artifact.at) || 0, artifact });
  for (const sub of subtasks) items.push({ kind: "subtask", at: stamp(sub.updated) || 0, sub });
  return items
    .map((item, i) => ({ item, i }))
    .sort((a, b) => a.item.at - b.item.at || a.i - b.i)
    .map(({ item }) => item);
}

/**
 * The Task Thread (ADR 0038): the brief, then everything that happened on the task in one timeline — the thread's
 * conversation with its traces, each run on a device as an activity block, plan moments, files and pull requests, and
 * subtasks' roll-ups. There is no separate session view: a run opens in place.
 */
export function TaskThreadPanel({
  taskKey,
  threadRoomId,
  linkedSessions,
  replyTo,
  onReplyTo,
  localThreadMessages,
  history,
  rounds = [],
  onFocusRound,
  artifacts,
  subtasks,
  renderArtifact,
  onTaskRefresh,
  onContextLoaded,
  onLatestReply,
  onOpenExternal,
  onTimelineGrow,
}: TaskThreadPanelProps) {
  const store = useWorkspaceStoreApi();
  const client = usePhase3Client();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const emberName = useWorkspace((s) => assistantName(s.state));
  const isPreview = connectionMode === "preview";
  const mentionInfo = useMentionNames(threadRoomId);

  const [messages, setMessages] = useState<ChatMsg[]>([]);
  const [earlier, setEarlier] = useState(false);
  const [loadingThread, setLoadingThread] = useState(false);
  const [loadingEarlier, setLoadingEarlier] = useState(false);
  const [threadSse, setThreadSse] = useState(false);
  const [liveTurn, setLiveTurn] = useState<Live | null>(null);

  const onTaskRefreshRef = useRef(onTaskRefresh);
  onTaskRefreshRef.current = onTaskRefresh;
  const onContextLoadedRef = useRef(onContextLoaded);
  onContextLoadedRef.current = onContextLoaded;
  useEffect(() => {
    setMessages([]);
    setEarlier(false);
    setLiveTurn(null);
    setThreadSse(false);
    if (threadRoomId === null) return undefined;
    if (!client || isPreview) {
      setMessages([...(PREVIEW_MESSAGES_BY_ROOM[threadRoomId] ?? [])]);
      return undefined;
    }
    const ctrl = new AbortController();
    const liveStore = createLiveStore();
    const unsub = liveStore.subscribe((s) => setLiveTurn(s.byRoom[threadRoomId] ?? null));
    setLoadingThread(true);

    client
      .getState({ room: threadRoomId, looking: true, signal: ctrl.signal })
      .then((res) => {
        if (ctrl.signal.aborted || res.notModified) return;
        setMessages(Array.isArray(res.state.chat) ? res.state.chat : []);
        setEarlier(Boolean(res.state.earlier));
        liveStore.getState().set(threadRoomId, isRoomLiveTurn(res.state.live) ? res.state.live : null);
        if (res.state.nodeCard?.summary !== undefined || Array.isArray(res.state.nodeLinks)) {
          onContextLoadedRef.current?.(res.state.nodeCard ?? null, Array.isArray(res.state.nodeLinks) ? res.state.nodeLinks : []);
        }
        setLoadingThread(false);
      })
      .catch(() => {
        if (!ctrl.signal.aborted) setLoadingThread(false);
      });

    if (typeof client.followRoomLive === "function") {
      fireAndForget(
        client.followRoomLive({
          room: threadRoomId,
          signal: ctrl.signal,
          onConnection: setThreadSse,
          onLegacyLive: (live) => liveStore.getState().set(threadRoomId, isRoomLiveTurn(live) ? live : null),
          onStreamEvent: (evt) => {
            const ls = liveStore.getState();
            switch (evt.kind) {
              case "snapshot":
                ls.applySnapshot(threadRoomId, evt.payload);
                break;
              case "delta":
                ls.applyDelta(threadRoomId, evt.payload);
                break;
              case "think":
                ls.applyThink(threadRoomId, evt.payload);
                break;
              case "step":
                ls.applyStep(threadRoomId, evt.payload);
                break;
              case "plan":
                ls.applyPlan(threadRoomId, evt.payload);
                break;
              case "subagent":
                ls.applySubagent(threadRoomId, evt.payload);
                break;
              case "chat_message":
                ls.handOff(threadRoomId, evt.payload.turn, evt.payload.message.id, evt.payload.agentId);
                setMessages((prev) => mergeById(prev, [evt.payload.message]));
                break;
              case "turn_end":
                ls.endTurn(threadRoomId, evt.payload.turn, evt.payload.agentId);
                onTaskRefreshRef.current();
                break;
            }
          },
        }),
      );
    }

    return () => {
      ctrl.abort();
      unsub();
    };
  }, [client, isPreview, threadRoomId]);

  const handleLoadEarlier = async () => {
    if (!client || threadRoomId === null || messages.length === 0) return;
    setLoadingEarlier(true);
    try {
      const page = await client.history(threadRoomId, { before: messages[0]!.id });
      const older = page.chat ?? [];
      setMessages((prev) => mergeById(older, prev));
      if (older.length === 0) setEarlier(false);
    } finally {
      setLoadingEarlier(false);
    }
  };

  // Preview: a message the person sends gets an answer that streams in, the way a live turn does.
  const [previewReplies, setPreviewReplies] = useState<ChatMsg[]>([]);
  const answered = useRef(new Set<number>());
  useEffect(() => {
    if (client && !isPreview) return undefined;
    const last = localThreadMessages[localThreadMessages.length - 1];
    if (!last?.mine || answered.current.has(last.id)) return undefined;
    answered.current.add(last.id);
    const words = PREVIEW_TASK_ANSWER.split(" ");
    let shown = 0;
    const startedAt = new Date().toISOString();
    const timer = setInterval(() => {
      shown += 2;
      if (shown >= words.length) {
        clearInterval(timer);
        setLiveTurn(null);
        setPreviewReplies((prev) => [
          ...prev,
          { id: Math.abs(last.id) + 1, mine: false, text: PREVIEW_TASK_ANSWER, time: "Now", at: new Date().toISOString() },
        ]);
        return;
      }
      setLiveTurn({ text: words.slice(0, shown).join(" "), doing: "Answering in this task", startedAt });
    }, 120);
    return () => {
      clearInterval(timer);
      setLiveTurn(null);
    };
  }, [client, isPreview, localThreadMessages]);

  const mergedMessages = useMemo(
    () => mergeById(mergeLocalBubbles(messages, localThreadMessages), previewReplies),
    [messages, localThreadMessages, previewReplies],
  );
  const onTimelineGrowRef = useRef(onTimelineGrow);
  onTimelineGrowRef.current = onTimelineGrow;
  const liveLength = liveTurn?.text.length ?? 0;
  useEffect(() => {
    onTimelineGrowRef.current?.();
  }, [mergedMessages.length, liveLength]);
  useEffect(() => {
    if (!onLatestReply) return;
    const latest = [...mergedMessages].reverse().find((m) => !m.mine && m.text.trim()) ?? null;
    onLatestReply(latest);
  }, [mergedMessages, onLatestReply]);
  const timeline = useMemo(
    () => buildTaskTimeline(mergedMessages, linkedSessions, history, artifacts, subtasks),
    [artifacts, history, linkedSessions, mergedMessages, subtasks],
  );
  // The run to open first: the one running, else the newest when the task has no conversation of its own.
  const openRun = linkedSessions.find((s) => isRunning(s.status))?.id ?? (threadRoomId === null ? linkedSessions[0]?.id : undefined);
  const openSession = (sessionId: string) => store.getState().navigate({ kind: "session", sessionId, transcript: true });

  return (
    <section data-testid="task-unified-thread" className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2 text-caption">
        <span className="font-semibold text-[var(--eh-text-secondary)]">Conversation</span>
        {timeline.length > 0 && <span className="text-[var(--eh-text-faint)]">{timeline.length}</span>}
        {threadSse && <Badge tone="success">Live</Badge>}
        <span data-testid="task-conversation-note" className="ml-auto inline-flex items-center gap-1.5 text-[var(--eh-text-faint)]">
          <Icon name="message" className="h-3 w-3" aria-hidden="true" />
          People and checkpoints only
        </span>
      </div>

      {earlier && (
        <div className="flex justify-center">
          <Button size="sm" variant="ghost" loading={loadingEarlier} onClick={() => fireAndForget(handleLoadEarlier())}>
            Load earlier messages
          </Button>
        </div>
      )}

      {loadingThread && timeline.length === 0 && <ActivityLoader size="sm" label="Loading task thread…" />}
      {!loadingThread && timeline.length === 0 && !liveTurn && (
        <p className="text-caption text-[var(--eh-text-muted)]">Nothing here yet. Send a message below to start or steer {taskKey}.</p>
      )}

      {timeline.map((item) => {
        switch (item.kind) {
          case "msg": {
            const msg = item.msg;
            return msg.mine ? (
              <div
                key={`m-${msg.id}`}
                data-testid={`task-thread-msg-${msg.id}`}
                className="ml-auto flex max-w-[82%] flex-col gap-1 rounded-[var(--eh-radius-card)] rounded-br-[6px] border border-[var(--eh-bubble-mine-edge)] bg-[var(--eh-bubble-mine)] px-3.5 py-2.5 text-list text-[var(--eh-on-bubble-mine)]"
              >
                <Markdown source={msg.text} onOpenLink={onOpenExternal} mentions={mentionInfo.names} />
                <span className="text-right text-micro opacity-70">{msg.time}</span>
              </div>
            ) : (
              <div key={`m-${msg.id}`} data-testid={`task-thread-msg-${msg.id}`} className="flex flex-col gap-1">
                <div className="flex items-center gap-2 text-caption">
                  <LivingEmberMark size={20} state="idle" />
                  <span className="font-semibold text-[var(--eh-text)]">{emberName}</span>
                  <span className="text-[var(--eh-text-faint)]">{msg.time}</span>
                </div>
                <div className="pl-7 text-list text-[var(--eh-text)]">
                  <Markdown source={msg.text} onOpenLink={onOpenExternal} mentions={mentionInfo.names} />
                  <InlineTurnTrace msg={msg} isPreview={isPreview} onOpenSession={openSession} />
                </div>
              </div>
            );
          }
          case "run":
            return (
              <RunBlock
                key={`r-${item.session.id}`}
                session={item.session}
                defaultOpen={item.session.id === openRun}
                replying={replyTo === item.session.id}
                onReply={() => onReplyTo(replyTo === item.session.id ? null : item.session.id)}
                onOpenExternal={onOpenExternal}
              />
            );
          case "moment": {
            // A word on the task's own record: the owner's on the right, the assistant's or a worker's as a message,
            // with the result round it published as a pill.
            const published = onFocusRound && item.moment.who !== "owner" ? roundOfMoment(item.moment, rounds) : null;
            return item.moment.who === "owner" ? (
              <div
                key={`h-${item.at}-${item.moment.text}`}
                data-testid="task-thread-moment"
                className="ml-auto flex max-w-[82%] flex-col gap-1 rounded-[var(--eh-radius-card)] rounded-br-[6px] border border-[var(--eh-bubble-mine-edge)] bg-[var(--eh-bubble-mine)] px-3.5 py-2.5 text-list text-[var(--eh-on-bubble-mine)]"
              >
                <Markdown source={item.moment.text} onOpenLink={onOpenExternal} />
                <span className="text-right text-micro opacity-70">{formatRelativeTime(item.moment.at)}</span>
              </div>
            ) : (
              <div key={`h-${item.at}-${item.moment.text}`} data-testid="task-thread-moment" className="flex flex-col gap-1">
                <div className="flex items-center gap-2 text-caption">
                  <LivingEmberMark size={20} state="idle" />
                  <span className="font-semibold text-[var(--eh-text)]">{emberName}</span>
                  <span className="text-[var(--eh-text-faint)]">{formatRelativeTime(item.moment.at)}</span>
                </div>
                <div className="flex flex-col pl-7 text-list text-[var(--eh-text)]">
                  <Markdown source={item.moment.text} onOpenLink={onOpenExternal} />
                  {published && onFocusRound && <RoundPill round={published} onFocus={onFocusRound} />}
                </div>
              </div>
            );
          }
          case "artifact":
            return <div key={`a-${item.artifact.id}`}>{renderArtifact(item.artifact)}</div>;
          case "subtask":
            return (
              <button
                key={`s-${item.sub.id}`}
                type="button"
                data-testid={`task-thread-subtask-${item.sub.id}`}
                onClick={() => store.getState().navigate({ kind: "task", taskId: item.sub.id })}
                className="flex items-center justify-between gap-3 rounded-[10px] border border-[var(--eh-border-subtle)] px-3 py-2 text-left text-caption transition-colors hover:bg-[var(--eh-hover)]"
              >
                <span className="flex min-w-0 items-center gap-2">
                  <Icon name="git-branch" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-muted)]" aria-hidden="true" />
                  <span className="font-mono text-[var(--eh-text-faint)]">{item.sub.key}</span>
                  <span className={cn("truncate font-medium text-[var(--eh-text)]", item.sub.status === "done" && "line-through")}>
                    {item.sub.title}
                  </span>
                </span>
                <Badge tone={item.sub.status === "done" ? "success" : item.sub.status === "working" ? "info" : "neutral"}>
                  {item.sub.plan ? `${item.sub.plan.done}/${item.sub.plan.total}` : item.sub.status}
                </Badge>
              </button>
            );
        }
      })}

      {liveTurn && typeof liveTurn.text === "string" && <LiveTurnView live={liveTurn} onOpenLink={onOpenExternal} />}
    </section>
  );
}
