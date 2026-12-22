import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Alert, Linking, Pressable, StyleSheet, View, useWindowDimensions, type ScrollViewInstance } from "react-native";
import { type Issue, type Plan, type RoomRow, type TaskArtifact } from "@/api";
import { mainRoom } from "@/config";
import { inBackground } from "@/log";
import { openChat } from "@/navigation/openChat";
import { openRoom, resolveThreadRoom } from "@/navigation/openTask";
import type { RootScreenProps } from "@/navigation/types";
import { actionsStore, prefsStore } from "@/services";
import { useApplySettings, useOpenSecondState, useTask } from "@/state/queries";
import { useTheme } from "@/theme";
import {
  ActionSheet,
  Button,
  Card,
  Collapsible,
  EmptyState,
  FoldRow,
  Icon,
  Loading,
  Screen,
  Section,
  SectionHeading,
  Text,
  TextField,
  usePullRefresh,
  type SheetAction,
} from "@/ui";
import { parseInstant } from "@/format/time";
import { Activity } from "./Activity";
import { taskCrumbs } from "./breadcrumb";
import { copyDraftFor } from "./copyDraft";
import { HandOffSheet } from "./HandOffSheet";
import { agentDisplayName, isOwnerTask } from "./owner";
import { pagePlan, pageStamp, stepLink } from "./plan";
import { PlanChecklist } from "./PlanChecklist";
import { planCounts, stepResults } from "./planView";
import { DecisionPanel } from "./Decision";
import { standing, timeline } from "./taskPage";
import { TaskActionsBar } from "./TaskActionsBar";
import { Results } from "./TaskProgress";
import { TaskRuns } from "./TaskRuns";
import { TaskReply } from "./TaskReply";
import { useTaskPlans } from "./useTaskPlans";
import { LiveActivityCard, ResultCard, ThreadBadge } from "./ThreadHero";
import {
  composerPlaceholder,
  conversation,
  elapsedWords,
  hasActiveRunner,
  planComplete,
  resultCallouts,
  resultText,
  splitHistory,
  splitOutputs,
  stepMeta,
  threadState,
  threadStateLabel,
} from "./threadState";
import { useMinute } from "./useMinute";
import { Details, Finding, Findings, Folded, History, SinceAsked, Subtasks } from "./TaskSections";
/**
 * A task's page as one Task Thread with one honest state (threadState): the badge, the one main action and the hero all
 * read it, so a run is never "Starting…" with every step done.
 *
 * Outputs first, in every state: what it came to, what to confirm, an HTML deliverable to open, its pictures and files.
 * Running: a Live Activity card above them (the ring, the step it's on). Waiting on you: the ask, flat under the outputs
 * (no card around it, no repeated title), with the recommended answer marked. Then the conversation (real words only)
 * and your reply, then hairline folds: Plan, Brief, Activity & logs (bookkeeping, runs, browser logs), Details.
 *
 * Above the title, where it sits (Room › Parent › Task). The rest of what you can do (Rename, Edit brief, Run on device,
 * Talk, Not now on your own, Archive) is in the "…" menu.
 */
export function TaskScreen({ route, navigation }: RootScreenProps<"Task">) {
  const { id } = route.params;
  const { colors, spacing } = useTheme();
  const state = useOpenSecondState();
  const fromState = state.data?.issues?.find((t) => t.id === id);
  const page = useTask(id);
  const pull = usePullRefresh(page.refetch);
  const scroll = useRef<ScrollViewInstance>(null);
  const askAt = useRef(0);
  // Where the conversation ends on the page: a send and a streaming answer scroll there.
  const chatAt = useRef({ y: 0, height: 0 });
  const { height: windowHeight } = useWindowDimensions();
  const sessionsAt = useRef(0);
  const plans = useTaskPlans();
  const full = page.data;
  const plan = plans ? pagePlan(page.data) : null;
  const { refetch } = page;
  // Asked again when the state says the task changed (with plans, also when its plan or its run moved); the first value
  // seen is what the page's own fetch already has.
  const updated = plans ? pageStamp(fromState) : fromState?.updated;
  const seen = useRef(updated);
  useEffect(() => {
    if (!updated || updated === seen.current) return;
    const first = seen.current === undefined;
    seen.current = updated;
    if (!first) inBackground(refetch(), "TaskScreen: refetch");
  }, [updated, refetch]);
  // The state's live fields; the page's own (history, runs, subtasks), and its artifacts and brief when the state has
  // none. The page is fetched again whenever the state says the task changed.
  const task: Issue | undefined = fromState
    ? { ...fromState, artifacts: fromState.artifacts ?? full?.artifacts, body: fromState.body ?? full?.body }
    : full;
  const key = task?.key;
  const title = task?.title;
  const [menuOpen, setMenuOpen] = useState(false);
  const [handingOff, setHandingOff] = useState(false);
  const [editingBrief, setEditingBrief] = useState(false);
  const apply = useApplySettings();
  const minute = useMinute();
  // Back reads where the task lives: your own go back to Tasks, your ember's to their room.
  const backTo = task ? backLabel(task, state.data?.rooms ?? [], full?.thread?.parent ?? null) : undefined;
  useLayoutEffect(() => {
    navigation.setOptions({
      ...(key ? { title: key } : {}),
      ...(backTo ? { headerBackTitle: backTo } : {}),
      headerRight: title
        ? () => (
            <Pressable onPress={() => setMenuOpen(true)} accessibilityRole="button" accessibilityLabel="Task menu" hitSlop={8}>
              <Icon name="ellipsis-horizontal-circle-outline" color={colors.accent} />
            </Pressable>
          )
        : undefined,
    });
  }, [navigation, key, title, colors.accent, backTo]);

  if (!task) {
    if (page.isError) return <EmptyState icon="document-text-outline" title="Task not found" message={page.error.message} />;
    return <Loading />;
  }
  const decision = task.status === "waiting" ? (task.decision ?? null) : null;
  const runs = timeline(full ?? task);
  const claimed = new Set((decision?.choices ?? []).flatMap((c) => c.media ?? []));
  const results = (task.artifacts ?? []).filter((a) => !claimed.has(a.id));
  const history = full?.history ?? [];
  const where = standing(full ?? task, runs);
  const answersInPage = (decision?.options.length ?? 0) > 0;
  const answer = (choice: string) => {
    copyDraftFor(choice, decision);
    actionsStore.getState().decide(task.id, choice);
    setTimeout(() => navigation.canGoBack() && navigation.goBack(), 350);
  };
  const room = state.data?.rooms?.find((r) => r.project != null && r.project === task.pid)?.id ?? mainRoom;
  const threadRoom = resolveThreadRoom(state.data, id, full?.thread?.room ?? task.threadRoom);
  const openRelatedTask = (targetId: number) => {
    const targetRoom = resolveThreadRoom(state.data, targetId);
    if (targetRoom != null) openRoom(navigation, prefsStore.getState().setRoom, targetRoom);
    else navigation.push("Task", { id: targetId });
  };
  // The page's own summary goes with its steps; the state's until the page answers.
  const summary = plans ? (plan?.summary ?? task.plan ?? null) : null;
  const shown: Plan | null = summary ? (plan ?? { steps: [], summary }) : null;
  const sessions = full?.sessions ?? [];
  // One state for the whole page: the badge, the hero and the one main action all read it.
  const live = threadState({ ...task, plan: summary ?? task.plan });
  const label = threadStateLabel({ ...task, plan: summary ?? task.plan });
  const counts = shown && shown.steps.length > 0 ? planCounts(shown) : { done: summary?.done ?? 0, total: summary?.total ?? 0 };
  const since = parseInstant(task.live?.since ?? task.live?.run?.started ?? null);
  const elapsed = live === "running" ? elapsedWords(since, minute) : null;
  const headline =
    live === "waiting"
      ? (task.action ?? decision?.question ?? summary?.current?.title ?? "Waiting on you")
      : live === "running" && hasActiveRunner(task) && !task.live?.run
        ? (task.live?.doing ?? summary?.current?.title ?? "Working on it")
        : (summary?.current?.title ?? task.live?.doing ?? task.live?.run?.title ?? "Working on it");
  // Room › Parent › Task: where it sits in the conversation tree.
  const crumbs = taskCrumbs({ ...task, thread: full?.thread }, state.data?.issues ?? [], state.data?.rooms ?? []);
  const openCrumb = (i: number) => {
    const crumb = crumbs[i];
    if (crumb?.task != null) navigation.push("Task", { id: crumb.task });
    else if (crumb?.room != null) openRoom(navigation, prefsStore.getState().setRoom, crumb.room);
  };
  const toAsk = decision ? () => scroll.current?.scrollTo({ y: Math.max(askAt.current - spacing.md, 0), animated: true }) : undefined;
  // Each step's result first, then what the task produced.
  const fromSteps = stepResults(shown).flatMap(({ step, link }): TaskArtifact[] => {
    const read = stepLink(link);
    if (!read || read.kind === "text") return [];
    return [
      {
        id: -step.id,
        kind: read.kind === "web" ? "link" : "file",
        name: `From: ${step.title}`,
        caption: read.kind === "server" && step.note ? step.note : read.text,
        url: link,
        at: step.finished ?? step.updated,
      },
    ];
  });
  // What it produced, an HTML deliverable first; its run logs go to Activity & logs.
  const { outputs, media, logs } = splitOutputs([...fromSteps, ...results]);
  const files = outputs;
  const openFile = (a: TaskArtifact) => {
    if (a.kind === "link" || /^https?:\/\//.test(a.url)) void Linking.openURL(a.url).catch(() => undefined);
    else navigation.navigate("File", { path: a.url, name: a.name, kind: a.kind === "video" ? "video" : a.thumb ? "image" : "file" });
  };
  const result = resultText(task, history);
  const said = conversation(history, result);
  // The bookkeeping lines (their own kind says so, or how they open) are kept out of the conversation, in Activity & logs.
  const { activity: traceHistory } = splitHistory(history);
  const stop = () =>
    Alert.alert(`Stop work on "${task.title}"?`, "It ends where it is; you can start it again later.", [
      { text: "Cancel", style: "cancel" },
      { text: "Stop", style: "destructive", onPress: () => apply.mutate({ taskStop: task.id }) },
    ]);
  const open = task.status !== "done" && task.status !== "canceled";
  const menu: SheetAction[] = [
    { label: "Rename", icon: "create-outline", onPress: () => navigation.navigate("RenameTask", { id: task.id, title: task.title }) },
    { label: "Edit brief", icon: "document-text-outline", onPress: () => setEditingBrief(true) },
    // A stalled or failed assistant task can be started again from here.
    ...(!isOwnerTask(task) && ((live === "ready" && !planComplete({ plan: summary ?? task.plan })) || live === "failed")
      ? [{ label: "Start now", icon: "play-circle-outline" as const, onPress: () => apply.mutate({ taskStart: task.id }) }]
      : []),
    ...(!isOwnerTask(task) && open
      ? [
          {
            label: "Run on device",
            icon: "laptop-outline" as const,
            onPress: () => navigation.navigate("RunOnDevice", { task: task.id, title: task.title }),
          },
        ]
      : []),
    {
      label: "Talk about it",
      icon: "chatbubble-outline",
      onPress: () => openChat(navigation, { room, draft: `About ${task.key} "${task.title}": ` }),
    },
    ...(isOwnerTask(task) && open && (task.status === "todo" || task.status === "waiting")
      ? [{ label: "Not now", icon: "time-outline" as const, onPress: () => actionsStore.getState().later(task.id) }]
      : []),
    ...(open ? [{ label: "Archive", icon: "archive-outline" as const, onPress: () => actionsStore.getState().archive(task.id) }] : []),
  ];
  // Everything the system did on its own: the full feed, the runs, the history and the run logs, folded.
  const trace = (
    <>
      <Text variant="caption" tone="tertiary" style={{ paddingHorizontal: spacing.xs }}>
        Kept out of the conversation
      </Text>
      {logs.length > 0 ? <Results items={logs} title="Logs" /> : null}
      {where && !plans ? (
        <Card>
          <Collapsible text={where.line} lines={4} />
        </Card>
      ) : null}
      <Activity runs={runs} sessions={sessions} history={traceHistory} artifacts={files} subtasks={full?.subtasks ?? []} />
      <View onLayout={(e) => (sessionsAt.current = e.nativeEvent.layout.y)}>
        <TaskRuns task={task} runs={runs} sessions={sessions} />
      </View>
      {decision ? <SinceAsked history={history} asked={decision.asked} question={decision.question} /> : null}
      {plans ? null : <History history={traceHistory} />}
    </>
  );
  const checklist = shown ? <PlanChecklist plan={shown} running={live === "running"} onAnswer={toAsk} /> : null;
  const decisionPanel = decision ? (
    <View onLayout={(e) => (askAt.current = e.nativeEvent.layout.y)}>
      <DecisionPanel
        decision={decision}
        decideBy={task.decideBy}
        updated={task.updated}
        artifacts={task.artifacts ?? []}
        onAnswer={answer}
      />
    </View>
  ) : null;
  return (
    <View style={{ flex: 1 }}>
      <Screen scroll {...pull} scrollRef={scroll}>
        <View style={{ gap: spacing.sm, paddingHorizontal: spacing.xs }}>
          <View accessibilityRole="header" accessibilityLabel={crumbs.map((c) => c.label).join(", ")} style={styles.crumbs}>
            {crumbs.map((crumb, i) => (
              <Text
                key={`${crumb.label}-${i}`}
                variant="footnote"
                tone={i === crumbs.length - 1 ? "secondary" : "accent"}
                weight={i === crumbs.length - 1 ? "600" : undefined}
                onPress={crumb.task != null || crumb.room != null ? () => openCrumb(i) : undefined}
              >
                {i > 0 ? `› ${crumb.label}` : crumb.label}
              </Text>
            ))}
          </View>
          <Text variant="title" selectable>
            {task.title}
          </Text>
          <View style={[styles.crumbs, { gap: spacing.sm }]}>
            <ThreadBadge state={live} label={label} />
            {threadRoom != null ? (
              <Button
                label="Open thread"
                icon="chatbubbles-outline"
                variant="plain"
                onPress={() => openRoom(navigation, prefsStore.getState().setRoom, threadRoom)}
              />
            ) : null}
            {isOwnerTask(task) && open ? (
              <Button
                label={`Hand off to ${agentDisplayName(state.data)}`}
                icon="flame-outline"
                variant="plain"
                onPress={() => setHandingOff(true)}
              />
            ) : null}
          </View>
        </View>
        {live === "running" ? (
          <LiveActivityCard
            state={live}
            done={counts.done}
            total={counts.total}
            headline={headline}
            meta={stepMeta(counts.done, counts.total, elapsed, live)}
          />
        ) : null}
        <ResultCard state={live} text={result} callouts={resultCallouts(result)} files={files} media={media} onOpenFile={openFile} />
        {live === "waiting" ? decisionPanel : null}
        {task.status !== "canceled" ? (
          <View
            style={{ gap: spacing.sm }}
            onLayout={(e) => (chatAt.current = { y: e.nativeEvent.layout.y, height: e.nativeEvent.layout.height })}
          >
            <View style={{ gap: 2 }}>
              <SectionHeading>{live === "waiting" && decision ? "Or answer in your own words" : "Conversation"}</SectionHeading>
              <Text variant="caption" tone="tertiary" style={{ paddingHorizontal: spacing.xs }}>
                People and checkpoints only
              </Text>
            </View>
            <TaskReply
              task={task}
              threadRoom={threadRoom}
              history={history}
              moments={said}
              placeholder={composerPlaceholder(live)}
              onSent={() => setTimeout(() => inBackground(page.refetch(), "TaskScreen: refetch"), 1_000)}
              onGrow={() =>
                // After the layout that grew it: the conversation's end sits just above the keyboard's reach.
                setTimeout(() => {
                  const { y, height } = chatAt.current;
                  scroll.current?.scrollTo({ y: Math.max(y + height - windowHeight * 0.6, 0), animated: true });
                }, 60)
              }
            />
          </View>
        ) : null}
        <Subtasks task={task} full={full} navigate={openRelatedTask} />
        <Finding task={full ?? task} navigate={openRelatedTask} />
        <Findings full={full} navigate={openRelatedTask} />
        {checklist && counts.total > 0 ? (
          <Folded title={`Plan · ${counts.done}/${counts.total}`} open={live === "running"}>
            {checklist}
          </Folded>
        ) : null}
        <BriefFold
          body={task.body ?? null}
          editing={editingBrief}
          saving={apply.isPending}
          onEdit={() => setEditingBrief(true)}
          onCancel={() => setEditingBrief(false)}
          onSave={(body) => apply.mutate({ taskSet: { id: task.id, body } }, { onSuccess: () => setEditingBrief(false) })}
        />
        <Folded title={logs.length > 0 ? `Activity & logs · ${logs.length} ${logs.length === 1 ? "log" : "logs"}` : "Activity & logs"}>
          {trace}
        </Folded>
        <Folded title="Details">
          <Details task={task} full={full} state={state.data} navigate={navigation} />
        </Folded>
      </Screen>
      <TaskActionsBar
        task={task}
        issues={state.data?.issues ?? []}
        decision={decision}
        answersInPage={answersInPage}
        state={live}
        onStop={stop}
        onMore={() => setMenuOpen(true)}
      />
      {menuOpen ? <ActionSheet visible title={task.title} actions={menu} onClose={() => setMenuOpen(false)} /> : null}
      <HandOffSheet
        task={handingOff ? task : null}
        rooms={state.data?.rooms}
        ember={agentDisplayName(state.data)}
        onClose={() => setHandingOff(false)}
        onHandedOff={(to) => openRoom(navigation, prefsStore.getState().setRoom, to)}
      />
    </View>
  );
}

/** The brief, folded by default: read it, or edit it in place. */
export function BriefFold({
  body,
  editing,
  saving,
  onEdit,
  onCancel,
  onSave,
}: {
  body: string | null;
  editing: boolean;
  saving: boolean;
  onEdit: () => void;
  onCancel: () => void;
  onSave: (body: string) => void;
}) {
  const { spacing } = useTheme();
  const [open, setOpen] = useState(false);
  const shown = open || editing;
  return (
    <Section>
      <FoldRow key="fold" title="Brief" open={shown} onToggle={() => (editing ? onCancel() : setOpen(!open))} />
      {shown ? (
        <View key="body" testID="thread-brief" style={{ padding: spacing.lg, gap: spacing.sm }}>
          {editing ? (
            <BriefEditor body={body} saving={saving} onCancel={onCancel} onSave={onSave} />
          ) : (
            <>
              {body?.trim() ? <Collapsible text={body.trim()} lines={12} /> : <Text tone="tertiary">No brief yet.</Text>}
              <Button label="Edit" icon="create-outline" variant="plain" onPress={onEdit} />
            </>
          )}
        </View>
      ) : null}
    </Section>
  );
}

/** Where back goes, as its label says: Tasks for your own task; your ember's task, its room (a thread's parent, its project's room, else Main). */
export function backLabel(task: Issue, rooms: readonly RoomRow[], threadParent: number | null): string {
  if (isOwnerTask(task)) return "Tasks";
  const byId = (id: number | null | undefined) => (id == null ? undefined : rooms.find((r) => r.id === id));
  const thread = byId(task.threadRoom);
  const home =
    byId(threadParent) ??
    (thread?.parent != null ? byId(thread.parent) : thread) ??
    rooms.find((r) => r.project != null && r.project === task.pid && r.task == null) ??
    byId(mainRoom);
  return home?.name ?? "Main";
}

/** Editing the brief: a fresh copy of it each time editing starts. */
function BriefEditor({
  body,
  saving,
  onCancel,
  onSave,
}: {
  body: string | null;
  saving: boolean;
  onCancel: () => void;
  onSave: (body: string) => void;
}) {
  const { spacing } = useTheme();
  const [draft, setDraft] = useState(body ?? "");
  return (
    <>
      <TextField value={draft} onChangeText={setDraft} multiline accessibilityLabel="The brief" placeholder="What done looks like…" />
      <View style={[styles.crumbs, { gap: spacing.sm }]}>
        <Button label="Save" onPress={() => onSave(draft.trim())} loading={saving} />
        <Button label="Cancel" variant="plain" onPress={onCancel} />
      </View>
    </>
  );
}

const styles = StyleSheet.create({
  crumbs: { flexDirection: "row", flexWrap: "wrap", alignItems: "center", columnGap: 6 },
});
