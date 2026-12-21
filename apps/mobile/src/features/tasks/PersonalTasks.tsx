import { useNavigation } from "@react-navigation/native";
import { useMemo, useState } from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { ApiError, OWNER, type OpenSecondState, type Issue } from "@/api";
import { emberName } from "@/features/ember/name";
import { openRoom, openTask, resolveThreadRoom } from "@/navigation/openTask";
import { actionsStore, prefsStore, syncQueueStore } from "@/services";
import { useApplySettings, useTasks } from "@/state/queries";
import { goalColors, useTheme } from "@/theme";
import { ActionSheet, EmptyState, PickChip, Section, Segmented, Text, TextField, type SheetAction } from "@/ui";
import { HandOffSheet } from "./HandOffSheet";
import { PersonalTaskRow } from "./PersonalTaskRow";
import {
  EFFORTS,
  PERSONAL_VIEWS,
  dayAfter,
  donePersonal,
  inProject,
  openPersonalTasks,
  personalLists,
  projectDot,
  projectsOf,
  todayDay,
  type Effort,
  type PersonalView,
} from "./personal";

export interface PersonalTasksProps {
  state: OpenSecondState;
  gone: ReadonlySet<number>;
  /** Home can't take a new task now: Quick Add saves it on the phone instead. */
  queueMode: boolean;
  homeName: string;
}

/**
 * Your own tasks, and only yours: a Quick Add bar, then Today, Upcoming, Anytime (filterable by project) and Done. Your
 * ember's work lives in its rooms; a task you'd rather it did is handed off from a row's menu.
 */
export function PersonalTasks({ state, gone, queueMode, homeName }: PersonalTasksProps) {
  const { spacing } = useTheme();
  const navigation = useNavigation();
  const [view, setView] = useState<PersonalView>("today");
  const [project, setProject] = useState<number | null | "all">("all");
  const [menuFor, setMenuFor] = useState<Issue | null>(null);
  const [handingOff, setHandingOff] = useState<Issue | null>(null);
  const apply = useApplySettings();
  const ember = emberName(state);
  const open = useMemo(() => openPersonalTasks(state.issues, gone), [state.issues, gone]);
  const lists = useMemo(() => personalLists(open), [open]);
  const closed = useTasks({ closed: true, owner: OWNER, limit: 100 }, view === "done");
  const done = useMemo(
    () => donePersonal([...(closed.data ?? []), ...(state.issues ?? [])].filter((t, i, all) => all.findIndex((o) => o.id === t.id) === i)),
    [closed.data, state.issues],
  );
  const projectFor = useProjectFor(state);

  const setDay = (task: Issue, day: string | null) => apply.mutate({ taskSet: { id: task.id, deadline: day } });
  const menu: SheetAction[] = menuFor
    ? [
        { label: "Do today", icon: "today-outline", onPress: () => setDay(menuFor, todayDay()) },
        { label: "Tomorrow", icon: "sunny-outline", onPress: () => setDay(menuFor, dayAfter(1)) },
        { label: "Next week", icon: "time-outline", onPress: () => setDay(menuFor, dayAfter(7)) },
        ...(menuFor.deadline ? [{ label: "No date", icon: "remove-circle-outline" as const, onPress: () => setDay(menuFor, null) }] : []),
        { label: `Hand off to ${ember}`, icon: "flame-outline", onPress: () => setHandingOff(menuFor) },
        { label: "Not now: next week", icon: "moon-outline", onPress: () => actionsStore.getState().later(menuFor.id) },
        { label: "Archive", icon: "archive-outline", destructive: true, onPress: () => actionsStore.getState().archive(menuFor.id) },
      ]
    : [];

  const row = (task: Issue) => (
    <PersonalTaskRow
      key={task.id}
      task={task}
      project={projectFor(task)}
      onOpen={() => openTask(navigation, prefsStore.getState().setRoom, task.id, resolveThreadRoom(state, task.id, task.threadRoom))}
      onToggle={() => actionsStore.getState().markDone(task.id, task.status !== "done")}
      onMenu={() => setMenuFor(task)}
    />
  );

  const anytimeProjects = projectsOf(lists.anytime, state.projects);
  const anytime = inProject(lists.anytime, project);

  return (
    <View style={{ gap: spacing.md }}>
      <QuickAdd state={state} queueMode={queueMode} homeName={homeName} />
      <Segmented options={PERSONAL_VIEWS} value={view} onChange={setView} accessibilityLabel="Tasks view" />
      {view === "today" ? (
        lists.today.length > 0 ? (
          <Section>{lists.today.map(row)}</Section>
        ) : (
          <EmptyState
            icon="sunny-outline"
            title="Nothing for today"
            message="A clear day. Pull something in from Anytime when you're ready."
          />
        )
      ) : null}
      {view === "upcoming" ? (
        lists.upcoming.length > 0 ? (
          lists.upcoming.map((day) => (
            <Section key={day.day} title={day.label} count={day.tasks.length}>
              {day.tasks.map(row)}
            </Section>
          ))
        ) : (
          <EmptyState icon="time-outline" title="Nothing scheduled" message="Tasks with a future date gather here, nearest first." />
        )
      ) : null}
      {view === "anytime" ? (
        <>
          {anytimeProjects.length > 0 ? (
            <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={{ gap: spacing.sm }}>
              <PickChip label="All" selected={project === "all"} onPress={() => setProject("all")} accessibilityLabel="All projects" />
              {anytimeProjects.map((p) => (
                <PickChip
                  key={p.id}
                  label={p.name}
                  selected={project === p.id}
                  onPress={() => setProject(project === p.id ? "all" : p.id)}
                  accessibilityLabel={`Only ${p.name}`}
                />
              ))}
              <PickChip
                label="No project"
                selected={project === null}
                onPress={() => setProject(project === null ? "all" : null)}
                accessibilityLabel="Only tasks in no project"
              />
            </ScrollView>
          ) : null}
          {anytime.length > 0 ? (
            <Section>{anytime.map(row)}</Section>
          ) : (
            <EmptyState icon="checkbox-outline" title="Your list is clear" message="Add something above whenever it comes to mind." />
          )}
        </>
      ) : null}
      {view === "done" ? (
        done.length > 0 ? (
          <Section>{done.map(row)}</Section>
        ) : (
          <EmptyState
            icon="checkmark-circle-outline"
            title={closed.isPending ? "Looking…" : "Nothing finished yet"}
            message="What you tick off lands here."
          />
        )
      ) : null}
      <ActionSheet visible={menuFor !== null} title={menuFor?.title} actions={menu} onClose={() => setMenuFor(null)} />
      <HandOffSheet
        task={handingOff}
        rooms={state.rooms}
        ember={ember}
        onClose={() => setHandingOff(null)}
        onHandedOff={(room) => openRoom(navigation, prefsStore.getState().setRoom, room)}
      />
    </View>
  );
}

/** Each task's project as its row shows it: the name and the goal's dot colour. */
function useProjectFor(state: OpenSecondState) {
  const { scheme } = useTheme();
  const palette = goalColors(scheme);
  return (task: Issue) => {
    if (task.pid == null) return null;
    const p = state.projects?.find((x) => x.id === task.pid);
    const name = p?.name ?? task.project;
    return name ? { name, color: projectDot(p, state.goals, palette) } : null;
  };
}

/**
 * Quick Add: type and press Enter, and the task is yours at once, with its project, Today and its effort when you picked
 * them. While Home sleeps it waits on the phone.
 */
export function QuickAdd({ state, queueMode, homeName }: { state: OpenSecondState | undefined; queueMode: boolean; homeName: string }) {
  const { spacing } = useTheme();
  const apply = useApplySettings();
  const [title, setTitle] = useState("");
  const [project, setProject] = useState<number | null>(null);
  const [today, setToday] = useState(false);
  const [effort, setEffort] = useState<Effort | null>(null);
  const [picking, setPicking] = useState(false);
  const projects = (state?.projects ?? []).filter((p) => p.status === "active");
  const projectName = projects.find((p) => p.id === project)?.name;
  const reset = () => {
    setTitle("");
    setToday(false);
    setEffort(null);
  };
  const add = () => {
    const clean = title.trim();
    if (!clean || apply.isPending) return;
    if (queueMode) {
      syncQueueStore.getState().enqueue("task", clean);
      reset();
      return;
    }
    apply.mutate(
      {
        taskCreate: clean,
        owner: OWNER,
        ...(project != null ? { project } : {}),
        ...(effort ? { size: effort } : {}),
        ...(today ? { deadline: todayDay() } : {}),
      },
      {
        onSuccess: reset,
        onError: (err) => {
          if (err instanceof ApiError && err.unreachable) {
            syncQueueStore.getState().enqueue("task", clean);
            reset();
          }
        },
      },
    );
  };
  const pickProject: SheetAction[] = [
    { label: "No project", icon: "remove-circle-outline", onPress: () => setProject(null) },
    ...projects.map((p) => ({ label: p.name, icon: "folder-outline" as const, onPress: () => setProject(p.id) })),
  ];
  return (
    <View testID="tasks-quick-add" style={{ gap: spacing.sm }}>
      <TextField
        value={title}
        onChangeText={setTitle}
        placeholder="Add a personal task..."
        accessibilityLabel="Add a personal task"
        returnKeyType="done"
        blurOnSubmit={false}
        onSubmitEditing={add}
      />
      <View style={[styles.pickers, { gap: spacing.sm }]}>
        {projects.length > 0 ? (
          <PickChip
            label={projectName ?? "Project"}
            icon="folder-outline"
            selected={project != null}
            onPress={() => setPicking(true)}
            accessibilityLabel={projectName ? `Project: ${projectName}` : "Pick a project"}
          />
        ) : null}
        <PickChip
          label="Today"
          icon="today-outline"
          selected={today}
          onPress={() => setToday(!today)}
          accessibilityLabel={today ? "For today, on" : "For today"}
        />
        {EFFORTS.map((e) => (
          <PickChip
            key={e}
            label={e}
            selected={effort === e}
            onPress={() => setEffort(effort === e ? null : e)}
            accessibilityLabel={`Effort ${e}`}
          />
        ))}
      </View>
      {queueMode ? (
        <Text variant="footnote" tone="secondary">
          Saves on this phone and syncs to {homeName} when it wakes.
        </Text>
      ) : null}
      {apply.isError && !(apply.error instanceof ApiError && apply.error.unreachable) ? (
        <Text variant="footnote" tone="danger">
          Not added: {apply.error.message}
        </Text>
      ) : null}
      <ActionSheet visible={picking} title="Project" actions={pickProject} onClose={() => setPicking(false)} />
    </View>
  );
}

const styles = StyleSheet.create({
  pickers: { flexDirection: "row", flexWrap: "wrap", alignItems: "center" },
});
