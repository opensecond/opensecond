import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ActivityIndicator, Pressable, View } from "react-native";
import { OWNER, ApiError, type ChatMsg, type Issue, type TaskMoment } from "@/api";
import { shortEmberName } from "@/features/ember/name";
import { AssistantBubble, UserBubble } from "@/features/chat/Bubbles";
import { assistantName } from "@/features/chat/channels";
import { MentionList } from "@/features/chat/MentionList";
import { insertMention, mentionAt, mentionCandidates, type MentionCandidate } from "@/features/chat/mentions";
import { StreamingBubble } from "@/features/chat/StreamingBubble";
import { parseInstant, weekdayClock } from "@/format/time";
import { inBackground } from "@/log";
import { useOpenLink } from "@/navigation/links";
import { api, talkStore } from "@/services";
import { useChat, useLive, useTalk } from "@/state/hooks";
import { liveLine } from "@/state/live";
import { useOpenSecondState, useRoomLive } from "@/state/queries";
import { delivered } from "@/state/talk";
import { useTheme } from "@/theme";
import { Card, Chip, Collapsible, Icon, Text, TextField } from "@/ui";
import { exchange } from "./taskPage";

interface TaskReplyProps {
  task: Issue;
  /** The task's own Scope: its conversation, answered like any Channel's. Null from a server one version behind. */
  threadRoom: number | null;
  history: TaskMoment[];
  /** The conversation to show above the box without a Scope; by default your last message and what came back since. */
  moments?: readonly TaskMoment[];
  onSent: () => void;
  /** The conversation grew while you follow it (you sent, a reply streams in): the page scrolls to its end. */
  onGrow?: () => void;
  /** The box's invitation; by default an answer while it waits, else a message. */
  placeholder?: string;
}

/**
 * The task's conversation, as a Channel's: your message shows at once as your bubble, goes into the task's own Scope, and
 * the answer streams in live under it; the page follows it down. From a server one version behind (no Scope on the task),
 * it goes to the task and shows as your bubble the same way.
 */
export function TaskReply(props: TaskReplyProps) {
  return props.threadRoom != null ? <ScopeReply {...props} room={props.threadRoom} /> : <TaskOnlyReply {...props} />;
}

/** How many of the Scope's newest messages show before "Show earlier". */
const SHOWN = 20;

function ScopeReply({ task, room, placeholder, onSent, onGrow }: TaskReplyProps & { room: number }) {
  const { spacing } = useTheme();
  const state = useOpenSecondState(room);
  useRoomLive(room);
  const data = state.data;
  const here = data !== undefined && (data.room === null || data.room === undefined || data.room === room);
  const held = useChat((s) => s.chats[room]);
  const chat = useMemo(() => held ?? (here ? (data?.chat ?? []) : []), [held, here, data?.chat]);
  const live = useLive((s) => liveLine(s, room, here ? data?.live : null));
  const pending = useTalk((s) => s.pending[room]);
  const landed = pending !== undefined && delivered(pending, chat);
  const openLink = useOpenLink();
  const [shown, setShown] = useState(SHOWN);
  const said = useMemo(() => chat.filter((m) => !m.event), [chat]);
  const visible = said.slice(-shown);
  const author = shortEmberName(assistantName(data), 24);
  const scope = data?.rooms?.find((r) => r.id === room);
  const assistant = assistantName(data);
  const taskStatus = useCallback((id: number) => data?.issues?.find((t) => t.id === id)?.status, [data?.issues]);

  // Followed from your send until the answer has landed: each new line, the pending bubble and the stream scroll it down.
  const [following, setFollowing] = useState(false);
  const growRef = useRef(onGrow);
  useEffect(() => {
    growRef.current = onGrow;
  });
  const liveText = live?.text ?? "";
  // Once the answer has landed (nothing streams, yours went, the newest line is the answer), it lets go.
  if (following && !live && (pending === undefined || landed) && said.at(-1)?.mine === false) setFollowing(false);
  useEffect(() => {
    if (following) growRef.current?.();
  }, [following, said.length, pending, liveText]);

  const send = (text: string) => {
    setFollowing(true);
    inBackground(talkStore.getState().send(room, { text, files: [], isThread: true }), "TaskReply: send");
    onSent();
  };

  return (
    <Card>
      {said.length > shown ? (
        <Pressable onPress={() => setShown((n) => n + SHOWN)} accessibilityRole="button" hitSlop={6}>
          <Text variant="footnote" tone="accent">
            Show earlier messages
          </Text>
        </Pressable>
      ) : null}
      {visible.map((m) => (
        <Line key={m.id} msg={m} author={author} onLink={openLink} taskStatus={taskStatus} />
      ))}
      {pending && !landed ? (
        <View testID="task-reply-pending" style={{ gap: spacing.xs }}>
          <UserBubble text={pending.text} files={pending.files} onLink={openLink} />
          {pending.note ? (
            <Pressable
              onPress={pending.failed ? () => inBackground(talkStore.getState().retry(room), "TaskReply: retry") : undefined}
              accessibilityRole={pending.failed ? "button" : undefined}
            >
              <Text variant="caption" tone={pending.failed ? "danger" : "tertiary"} align="right">
                {pending.note}
              </Text>
            </Pressable>
          ) : null}
        </View>
      ) : null}
      {live && liveText.trim() !== "" ? (
        <StreamingBubble text={liveText} turnId={live.turn ?? null} onLink={openLink} />
      ) : live ? (
        <WorkingLine doing={live.doing} />
      ) : null}
      {said.length === 0 && !pending && !live ? (
        <Text variant="footnote" tone="tertiary">
          Nothing here yet. Send a message to start or steer {task.key}.
        </Text>
      ) : null}
      <ReplyBox
        task={task}
        placeholder={placeholder}
        sending={false}
        onSend={send}
        mentionables={(query) => mentionCandidates(query, scope?.agents ?? [], scope?.externalConnections ?? [], data?.agents, assistant)}
      />
    </Card>
  );
}

/** A message in the task's Scope: yours as your bubble, an answer as the assistant's. */
function Line({
  msg,
  author,
  onLink,
  taskStatus,
}: {
  msg: ChatMsg;
  author: string;
  onLink: (url: string) => void;
  taskStatus: (id: number) => Issue["status"] | undefined;
}) {
  return msg.mine ? (
    <UserBubble text={msg.text} files={msg.files} reply={msg.reply} quotes={msg.quotes} onLink={onLink} />
  ) : (
    <AssistantBubble
      messageId={msg.id}
      text={msg.text}
      files={msg.files}
      reply={msg.reply}
      quotes={msg.quotes}
      trace={msg.trace}
      refs={msg.refs}
      rollup={msg.rollup}
      author={author}
      at={msg.at}
      onLink={onLink}
      taskStatus={taskStatus}
    />
  );
}

function WorkingLine({ doing }: { doing: string | null }) {
  const { colors, spacing } = useTheme();
  return (
    <View style={{ flexDirection: "row", alignItems: "center", gap: spacing.sm }}>
      <ActivityIndicator size="small" color={colors.working} />
      <Text variant="footnote" tone="secondary" numberOfLines={1} style={{ flex: 1 }}>
        {doing ?? "Working…"}
      </Text>
    </View>
  );
}

/** One message of yours on its way to a task without a Scope: shown at once, marked only if it didn't go. */
interface Outgoing {
  id: number;
  text: string;
  failed: string | null;
}

/** A task from a server one version behind: your message goes to the task and stays as your bubble, no toast. */
function TaskOnlyReply({ task, history, moments, placeholder, onSent, onGrow }: TaskReplyProps) {
  const { spacing } = useTheme();
  const openLink = useOpenLink();
  const [outgoing, setOutgoing] = useState<Outgoing[]>([]);
  const [sending, setSending] = useState(false);
  // What the task's history already has of yours needn't show twice.
  const recorded = useMemo(() => new Set(history.filter((m) => m.who === OWNER).map((m) => m.text.trim())), [history]);
  const shown = outgoing.filter((o) => o.failed !== null || !recorded.has(o.text));
  const growRef = useRef(onGrow);
  useEffect(() => {
    growRef.current = onGrow;
  });
  useEffect(() => {
    if (outgoing.length > 0) growRef.current?.();
  }, [outgoing]);
  const send = (text: string) => {
    const id = Date.now();
    setOutgoing((all) => [...all, { id, text, failed: null }]);
    setSending(true);
    api.tasks
      .message(task.id, { text, files: [] })
      .then(() => onSent())
      .catch((error: unknown) => {
        const reason = error instanceof ApiError && !error.unreachable ? error.message : "can't reach OpenSecond";
        setOutgoing((all) => all.map((o) => (o.id === id ? { ...o, failed: `Not sent: ${reason}` } : o)));
      })
      .finally(() => setSending(false));
  };
  return (
    <Card>
      {(moments ?? exchange(history)).map((moment, i) => (
        <Moment key={`${moment.at}-${i}`} moment={moment} />
      ))}
      {shown.map((o) => (
        <View key={o.id} style={{ gap: spacing.xs }}>
          <UserBubble text={o.text} onLink={openLink} />
          {o.failed ? (
            <Text variant="caption" tone="danger" align="right">
              {o.failed}
            </Text>
          ) : null}
        </View>
      ))}
      <ReplyBox task={task} placeholder={placeholder} sending={sending} onSend={send} />
    </Card>
  );
}

/** The box under the task's conversation, with the `@` typeahead when the task has a Scope. */
function ReplyBox({
  task,
  placeholder,
  sending,
  onSend,
  mentionables,
}: {
  task: Issue;
  placeholder?: string;
  sending: boolean;
  onSend: (text: string) => void;
  mentionables?: (query: string) => readonly MentionCandidate[];
}) {
  const { colors, spacing } = useTheme();
  const [text, setText] = useState("");
  const named = shortEmberName(assistantName(useOpenSecondState().data), 24);
  const called = named === "Your assistant" ? "your assistant" : named;
  const typing = mentionables ? mentionAt(text) : null;
  const names = typing && mentionables ? mentionables(typing.query) : [];
  const ready = text.trim() !== "" && !sending;
  const send = () => {
    if (!ready) return;
    onSend(text.trim());
    setText("");
  };
  return (
    <View style={{ gap: spacing.xs }}>
      {typing && names.length > 0 ? (
        <MentionList
          items={names}
          onPick={(c) => {
            const at = mentionAt(text);
            if (at) setText(insertMention(text, at.start, c.handle));
          }}
        />
      ) : null}
      <View style={{ flexDirection: "row", alignItems: "flex-end", gap: spacing.sm }}>
        <TextField
          value={text}
          onChangeText={setText}
          multiline
          placeholder={placeholder ?? (task.status === "waiting" ? "Answer in your own words…" : `Message ${called} about this task…`)}
          accessibilityLabel="Your message on the task"
          style={{ flex: 1 }}
        />
        <Pressable
          onPress={send}
          disabled={!ready}
          accessibilityRole="button"
          accessibilityLabel="Send"
          accessibilityState={{ disabled: !ready, busy: sending }}
          hitSlop={6}
        >
          <Icon name="arrow-up-circle" size={36} color={ready ? colors.accent : colors.textTertiary} />
        </Pressable>
      </View>
    </View>
  );
}

/** One step on the task: who took it, what it says, when. */
export function Moment({ moment }: { moment: TaskMoment }) {
  const { spacing } = useTheme();
  const at = parseInstant(moment.at);
  const mine = moment.who === OWNER;
  const assistant = shortEmberName(assistantName(useOpenSecondState().data), 16);
  return (
    <View style={{ flexDirection: "row", gap: spacing.sm, alignItems: "flex-start" }}>
      <Chip label={mine ? "You" : assistant} tone={mine ? "working" : "warning"} />
      <View style={{ flex: 1, gap: 2 }}>
        <Collapsible text={moment.text} lines={4} variant="callout" />
        {at ? (
          <Text variant="caption" tone="tertiary">
            {weekdayClock(at)}
          </Text>
        ) : null}
      </View>
    </View>
  );
}
