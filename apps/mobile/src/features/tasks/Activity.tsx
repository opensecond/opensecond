import { useNavigation } from "@react-navigation/native";
import { useState } from "react";
import { Linking, Pressable, StyleSheet, View } from "react-native";
import { OWNER, type Issue, type RunInfo, type RunnerSession, type TaskArtifact, type TaskMoment } from "@/api";
import { useMoveToTask, useSessionMenu, type MoveTo } from "@/features/sessions/SessionMenu";
import { shortTitle } from "@/features/sessions/sessionList";
import { daysFromToday, weekday } from "@/format/time";
import { openSessionThread, openTask, resolveSessionThread, resolveThreadRoom } from "@/navigation/openTask";
import { prefsStore } from "@/services";
import { useOpenSecondState } from "@/state/queries";
import { useTheme, type Palette } from "@/theme";
import { Chip, Icon, ListRow, Section, Segmented, Text, type IconName } from "@/ui";
import type { ActivityItem } from "./plan";
import { activityFeed, type FeedFilter, type FeedItem } from "./planView";
import { Spinner } from "./PlanMarks";
import { runWho } from "./runList";
import { runTones } from "./TaskProgress";

const filters: { value: FeedFilter; label: string }[] = [
  { value: "all", label: "All" },
  { value: "turns", label: "Turns" },
  { value: "plan", label: "Plan" },
  { value: "files", label: "Files" },
];

/**
 * The Task Thread (ADR 0038): what happened on a task, under its plan and its ask, in one feed, newest first, with a
 * filter: each turn of work in a line or two (what it was asked, the first line of its answer, its STATUS) with its run
 * one tap away, the history (ticks, skips, blocks, plan changes), what it produced, and its subtasks where they last
 * moved. Every run is listed under Runs on devices (TaskRuns).
 */
export function Activity({
  runs,
  sessions,
  history,
  artifacts,
  subtasks = [],
}: {
  runs: RunInfo[];
  sessions: RunnerSession[];
  history: TaskMoment[];
  artifacts: TaskArtifact[];
  subtasks?: Issue[];
}) {
  const { spacing } = useTheme();
  const move = useMoveToTask();
  const [filter, setFilter] = useState<FeedFilter>("all");
  const [all, setAll] = useState(false);
  const items = activityFeed(runs, sessions, history, artifacts, filter, subtasks);
  const shown = all ? items : items.slice(0, 8);
  const turns = runs.length;
  // Nothing has happened yet: no feed to filter.
  if (activityFeed(runs, sessions, history, artifacts, "all", subtasks).length === 0) return null;
  return (
    <>
      <View style={{ gap: spacing.sm }}>
        <Section
          title="Activity"
          action={turns > 0 ? <Text variant="footnote" tone="secondary">{`${turns} ${turns === 1 ? "turn" : "turns"}`}</Text> : undefined}
        >
          <View key="filter" style={{ padding: spacing.sm }}>
            <Segmented options={filters} value={filter} onChange={setFilter} accessibilityLabel="Show in the activity" />
          </View>
          {shown.map((item, i) => (
            <FeedRow key={`${item.kind}-${i}`} item={item} move={move} />
          ))}
          {shown.length === 0 ? <ListRow key="none" title="Nothing here yet." /> : null}
          {items.length > shown.length ? (
            <ListRow key="all" title={`Show all ${items.length}`} onPress={() => setAll(true)} opens={false} />
          ) : null}
        </Section>
      </View>
    </>
  );
}

/** "14:05" today; "Mon" and the time before. */
function when(at: number): [string, string | null] {
  if (!at || at === Number.MAX_SAFE_INTEGER) return ["", null];
  const date = new Date(at);
  const time = date.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  return [time, daysFromToday(date) === 0 ? null : weekday(date)];
}

function FeedRow({ item, move }: { item: FeedItem; move: MoveTo | undefined }) {
  const { colors, spacing } = useTheme();
  const [time, day] = when(item.at);
  return (
    <View style={[styles.row, { gap: spacing.md, padding: spacing.lg, backgroundColor: colors.surface }]}>
      <View style={styles.time} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
        <Text variant="caption" tone="tertiary">
          {time}
        </Text>
        {day ? (
          <Text variant="caption" tone="tertiary">
            {day}
          </Text>
        ) : null}
      </View>
      <View style={styles.fill}>
        {item.kind === "turn" ? (
          <Turn item={item.item} time={[day, time].filter(Boolean).join(" ")} move={move} />
        ) : item.kind === "moment" ? (
          <Moment moment={item.moment} time={[day, time].filter(Boolean).join(" ")} />
        ) : item.kind === "subtask" ? (
          <Subtask task={item.task} />
        ) : (
          <File artifact={item.artifact} />
        )}
      </View>
    </View>
  );
}

function Turn({ item, time, move }: { item: ActivityItem; time: string; move: MoveTo | undefined }) {
  const { spacing } = useTheme();
  const { run, status, session } = item;
  const said = item.said ?? (item.going ? (run.started ? "Working on it…" : "Not started yet") : null);
  return (
    <View style={{ gap: spacing.xs }}>
      <View
        accessible
        accessibilityLabel={[
          time,
          item.going ? "running now" : null,
          item.asked ? `Asked: ${item.asked}` : null,
          said,
          status?.text,
          item.failed ? `Turn ${item.failed}` : null,
        ]
          .filter(Boolean)
          .join(". ")}
        style={{ gap: spacing.xs }}
      >
        {item.asked ? (
          <Text variant="footnote" tone="secondary" numberOfLines={1}>
            Asked: {item.asked}
          </Text>
        ) : null}
        {said ? (
          <View style={[styles.line, { gap: spacing.sm }]}>
            {item.going ? <Spinner size={12} /> : null}
            <Text variant="callout" tone={item.said ? "primary" : "tertiary"} numberOfLines={3} style={styles.fill}>
              {said}
            </Text>
          </View>
        ) : null}
        {status ? (
          <Chip label={status.text} tone={status.kind === "working" ? "running" : runTones[status.kind]} />
        ) : item.failed ? (
          <Chip label={`Turn ${item.failed}`} tone="danger" />
        ) : null}
      </View>
      {session ? (
        <TurnSession session={session} move={move} />
      ) : item.viewer ? (
        <TurnViewer id={item.viewer} name={runWho(run, [])} />
      ) : null}
    </View>
  );
}

/** The transcript or linked thread of a turn whose session the page doesn't list (a worker's), one tap away. */
function TurnViewer({ id, name }: { id: string; name: string }) {
  const { colors, spacing } = useTheme();
  const navigation = useNavigation();
  const state = useOpenSecondState();
  const hasThread = resolveSessionThread(state.data, id).threadRoom != null;
  return (
    <Pressable
      onPress={() =>
        openSessionThread(navigation, prefsStore.getState().setRoom, { id, title: name }, state.data, {
          push: true,
          transcript: !hasThread,
        })
      }
      hitSlop={8}
      accessibilityRole="button"
      accessibilityLabel={hasThread ? `Open thread ${name}` : `Open session ${name}`}
      style={[styles.line, { gap: spacing.xs, alignSelf: "flex-start" }]}
    >
      <Icon name={hasThread ? "chatbubbles-outline" : "terminal-outline"} size={13} color={colors.textTertiary} />
      <Text variant="footnote" tone="secondary" numberOfLines={1} style={styles.shrink}>
        {name}
      </Text>
      <Text variant="footnote" tone="accent" weight="600">
        {hasThread ? " · Open thread ›" : " · Open session ›"}
      </Text>
    </Pressable>
  );
}

/** A turn's session or linked thread, one tap away; a long press offers Move to task…. */
function TurnSession({ session, move }: { session: RunnerSession; move: MoveTo | undefined }) {
  const { colors, spacing } = useTheme();
  const navigation = useNavigation();
  const state = useOpenSecondState();
  const menu = useSessionMenu(session, move);
  const title = shortTitle(session.title);
  const hasThread = resolveSessionThread(state.data, session.id, session).threadRoom != null;
  return (
    <>
      <Pressable
        {...menu.press}
        onPress={() =>
          openSessionThread(navigation, prefsStore.getState().setRoom, { ...session, title }, state.data, {
            push: true,
            transcript: !hasThread,
          })
        }
        hitSlop={8}
        accessibilityRole="button"
        accessibilityLabel={hasThread ? `Open thread ${title}` : `Open session ${title}`}
        style={[styles.line, { gap: spacing.xs, alignSelf: "flex-start" }]}
      >
        <Icon name={hasThread ? "chatbubbles-outline" : "terminal-outline"} size={13} color={colors.textTertiary} />
        <Text variant="footnote" tone="secondary" numberOfLines={1} style={styles.shrink}>
          {`${title} on ${session.place}`}
        </Text>
        <Text variant="footnote" tone="accent" weight="600">
          {hasThread ? " · Open thread ›" : " · Open session ›"}
        </Text>
      </Pressable>
      {menu.sheet}
    </>
  );
}

const momentMarks: [RegExp, IconName, keyof Palette][] = [
  [/\bticked\b/i, "checkmark", "done"],
  [/\bskipped\b/i, "remove", "textTertiary"],
  [/\bblocked\b/i, "alert-circle-outline", "danger"],
  [/\b(plan|step)\b/i, "list-outline", "textSecondary"],
];

function Moment({ moment, time }: { moment: TaskMoment; time: string }) {
  const { colors, spacing } = useTheme();
  const [, icon, tint] = momentMarks.find(([test]) => test.test(moment.text)) ?? [null, "ellipse-outline", "textTertiary"];
  const who = moment.who === OWNER ? "You" : null;
  return (
    <View
      style={[styles.line, { gap: spacing.sm, alignItems: "flex-start" }]}
      accessible
      accessibilityLabel={`${time}. ${who ? `${who}: ` : ""}${moment.text}`}
    >
      <View style={{ paddingTop: 2 }}>
        <Icon name={icon} size={14} color={colors[tint]} />
      </View>
      <Text variant="footnote" tone="secondary" style={styles.fill}>
        {who ? <Text variant="footnote" weight="600">{`${who}: `}</Text> : null}
        {moment.text}
      </Text>
    </View>
  );
}

/** A subtask's roll-up in its parent's thread: its key, title and where its plan stands; opens it. */
function Subtask({ task }: { task: Issue }) {
  const { colors, spacing } = useTheme();
  const navigation = useNavigation();
  const state = useOpenSecondState();
  const where = task.plan ? `${task.plan.done}/${task.plan.total}` : task.status;
  return (
    <Pressable
      onPress={() => openTask(navigation, prefsStore.getState().setRoom, task.id, resolveThreadRoom(state.data, task.id, task.threadRoom))}
      accessibilityRole="button"
      accessibilityLabel={`Open subtask ${task.key} ${task.title}, ${where}`}
      style={[styles.line, { gap: spacing.sm }]}
    >
      <Icon name="git-branch-outline" size={14} color={colors.textTertiary} />
      <Text variant="footnote" tone="secondary" numberOfLines={1} style={styles.shrink}>
        {`${task.key} ${task.title}`}
      </Text>
      <Text variant="footnote" tone="accent" weight="600">
        {` · ${where} ›`}
      </Text>
    </Pressable>
  );
}

function File({ artifact }: { artifact: TaskArtifact }) {
  const { colors, spacing } = useTheme();
  const navigation = useNavigation();
  const web = /^https?:\/\//.test(artifact.url);
  const open = () => {
    if (web) void Linking.openURL(artifact.url).catch(() => undefined);
    else
      navigation.navigate("File", {
        path: artifact.url,
        name: artifact.name,
        kind: artifact.kind === "video" ? "video" : artifact.thumb ? "image" : "file",
      });
  };
  return (
    <Pressable
      onPress={open}
      accessibilityRole={web ? "link" : "button"}
      accessibilityLabel={`Open ${artifact.caption ?? artifact.name}`}
      style={[styles.line, { gap: spacing.sm }]}
    >
      <Icon name={web ? "link-outline" : "document-outline"} size={14} color={colors.accent} />
      <Text variant="footnote" tone="accent" numberOfLines={1} style={styles.shrink}>
        {artifact.caption ?? artifact.name}
      </Text>
    </Pressable>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row" },
  line: { flexDirection: "row", alignItems: "center" },
  time: { width: 40, alignItems: "flex-start" },
  fill: { flex: 1 },
  shrink: { flexShrink: 1 },
});
