import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Alert, Linking, Pressable, ScrollView, StyleSheet, View } from "react-native";
import {
  isUnsupportedThreadRoute,
  OWNER,
  STEP_STATE,
  type Decision,
  type Issue,
  type OpenSecondState,
  type Plan,
  type TaskArtifact,
  type TaskLink,
  type TaskPage,
} from "@/api";
import { parseDay, shortDate } from "@/format/time";
import { actionsStore, api } from "@/services";
import { inBackground } from "@/log";
import { useApplySettings } from "@/state/queries";
import { queryKeys } from "@/state/query";
import { useTheme } from "@/theme";
import type { CastRole } from "@/theme/warm";
import { Button, Collapsible, Icon, ListRow, Loading, Section, SectionHeading, Sheet, TeammateAvatar, Text, TextField } from "@/ui";
import { chatInk } from "./chatCard";
import { warmAssistantSurface } from "./chatSurface";
import { threadStatusPhrase } from "./threadChatModel";
import { planComplete, type ThreadPillSummary } from "./threadSecondScreen";

function isOwnerThread(task: Pick<Issue, "owner">): boolean {
  return task.owner === OWNER;
}

function choiceLabel(choice: string): string {
  const trimmed = choice.trim();
  return trimmed || "Choose";
}

function CorePlanSteps({ plan }: { plan: Plan }) {
  const { colors, radius, spacing } = useTheme();
  const steps = plan.steps ?? [];
  if (steps.length === 0) return null;
  return (
    <View style={{ gap: spacing.xs }}>
      <SectionHeading>Plan</SectionHeading>
      <View style={{ backgroundColor: colors.surface, borderRadius: radius.lg, padding: spacing.sm, gap: spacing.xs }}>
        {steps.map((step) => {
          const done = step.state === STEP_STATE.done;
          const doing = step.state === STEP_STATE.doing;
          const blocked = step.state === STEP_STATE.blocked;
          const icon = done ? "checkmark-circle" : blocked ? "alert-circle-outline" : doing ? "radio-button-on" : "ellipse-outline";
          const color = done ? colors.done : blocked ? colors.warning : doing ? colors.accent : colors.textTertiary;
          return (
            <View key={step.id} style={{ flexDirection: "row", alignItems: "center", gap: spacing.sm, paddingVertical: 4 }}>
              <Icon name={icon} size={18} color={color} />
              <Text variant="callout" tone={done ? "secondary" : "primary"} style={{ flex: 1 }}>
                {step.title}
              </Text>
            </View>
          );
        })}
      </View>
    </View>
  );
}

function CoreOutputFiles({
  files,
  media,
  onOpenFile,
}: {
  files: readonly TaskArtifact[];
  media: readonly TaskArtifact[];
  onOpenFile: (file: TaskArtifact) => void;
}) {
  const all = [...files, ...media];
  if (all.length === 0) return null;
  return (
    <Section title="Files">
      {all.map((file) => (
        <ListRow
          key={file.id}
          icon={file.kind === "link" ? "link-outline" : "document-text-outline"}
          title={file.name}
          subtitle={file.caption ?? undefined}
          onPress={() => onOpenFile(file)}
        />
      ))}
    </Section>
  );
}

function CoreDecisionSheetBody({ decision, onAnswer }: { decision: Decision; onAnswer: (choice: string) => void }) {
  const { spacing } = useTheme();
  const options = decision.options ?? [];
  return (
    <View testID="thread-decision" style={{ gap: spacing.md }}>
      <Text variant="headline">{decision.question}</Text>
      {decision.context?.trim() ? (
        <Text variant="callout" tone="secondary">
          {decision.context.trim()}
        </Text>
      ) : null}
      {options.length > 0 ? (
        <View style={{ gap: spacing.sm }}>
          {options.map((option, idx) => (
            <Button
              key={option}
              label={choiceLabel(option)}
              variant={decision.recommend === idx ? "primary" : "secondary"}
              block
              onPress={() => onAnswer(option)}
            />
          ))}
        </View>
      ) : null}
    </View>
  );
}

export interface ThreadInfoSheetProps {
  visible: boolean;
  onClose: () => void;
  room: number;
  taskId: number;
  title: string;
  agentName: string;
  agentRole: CastRole;
  issue?: Issue;
  fullTask?: TaskPage;
  data?: OpenSecondState;
  summary: ThreadPillSummary;
  pinnedCount?: number;
  onOpenAssignee: () => void;
  onOpenFile: (file: TaskArtifact) => void;
  onOpenRelatedTask: (taskId: number) => void;
  onOpenLiveScreen: () => void;
  onOpenNotifications: () => void;
  onOpenPins?: () => void;
  onOpenNodeDetails?: () => void;
  onRunOnDevice: () => void;
  onAnswer?: () => void;
}

/** Unified thread sheet opened by tapping the agent name/topic in the header. */
export function ThreadInfoSheet({
  visible,
  onClose,
  room,
  taskId,
  title,
  agentName,
  agentRole,
  issue,
  fullTask,
  data,
  summary,
  pinnedCount = 0,
  onOpenAssignee,
  onOpenFile,
  onOpenRelatedTask,
  onOpenLiveScreen,
  onOpenNotifications,
  onOpenPins,
  onOpenNodeDetails,
  onRunOnDevice,
  onAnswer,
}: ThreadInfoSheetProps) {
  const { colors, spacing } = useTheme();
  const queryClient = useQueryClient();
  const apply = useApplySettings();
  const [subPage, setSubPage] = useState<null | "files" | "instructions" | "settings">(null);
  const [editingBrief, setEditingBrief] = useState(false);
  const [briefDraft, setBriefDraft] = useState("");
  const [savingBrief, setSavingBrief] = useState(false);

  const handleClose = () => {
    setSubPage(null);
    setEditingBrief(false);
    onClose();
  };

  const invalidateThread = () => {
    inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.thread(room) }), "ThreadInfo: thread");
    inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.allThreads }), "ThreadInfo: threads");
    inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.allStates }), "ThreadInfo: states");
    inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.task(taskId) }), "ThreadInfo: task");
  };

  const runCanonicalOrFallback = async (call: () => Promise<unknown>, fallback: () => void, onSuccess?: () => void) => {
    try {
      await call();
      invalidateThread();
      onSuccess?.();
    } catch (err) {
      if (isUnsupportedThreadRoute(err)) {
        fallback();
        return;
      }
      Alert.alert("Couldn't update thread", err instanceof Error ? err.message : "Try again.");
    }
  };

  const task = issue ? { ...issue, body: issue.body ?? fullTask?.body, artifacts: issue.artifacts ?? fullTask?.artifacts } : fullTask;
  const project = data?.ui?.hideProjects ? undefined : data?.projects?.find((p) => p.id === task?.pid);
  const goal = data?.ui?.hideGoals ? undefined : data?.goals?.find((g) => g.id === task?.goal);
  const dueDay = parseDay(task?.due);
  const deadlineDay = parseDay(task?.deadline);
  const open = task ? task.status !== "done" && task.status !== "canceled" : false;
  const filesCount = summary.outputs.length + summary.media.length + summary.prLinks.length;
  const subtasks = (fullTask?.subtasks ?? []).filter((s) => s.status !== "canceled");
  const statusKind =
    summary.state === "running"
      ? "running"
      : summary.state === "waiting"
        ? "waiting"
        : summary.state === "done"
          ? "done"
          : summary.state === "failed"
            ? "failed"
            : "ready";
  const statusLabel = `${agentName} ${threadStatusPhrase(statusKind)}`;

  const confirmStop = () => {
    Alert.alert("Stop work on this thread?", "Queued messages are kept unread until you send them or reply.", [
      { text: "Cancel", style: "cancel" },
      {
        text: "Stop",
        style: "destructive",
        onPress: () => {
          handleClose();
          inBackground(
            runCanonicalOrFallback(
              () => api.threads.update(room, { stop: true }),
              () => apply.mutate({ taskStop: taskId }),
            ),
            "ThreadInfo: stop",
          );
        },
      },
    ]);
  };

  const sheetTitle =
    subPage === "files"
      ? "Files"
      : subPage === "instructions"
        ? "Full instructions"
        : subPage === "settings"
          ? "Model, computer, alerts"
          : title;

  return (
    <Sheet visible={visible} title={sheetTitle} onClose={handleClose} right={{ label: "Done", onPress: handleClose, strong: true }}>
      <ScrollView contentContainerStyle={{ padding: spacing.lg, gap: spacing.md }}>
        {subPage !== null ? (
          <Pressable
            testID="thread-info-back"
            onPress={() => {
              setEditingBrief(false);
              setSubPage(null);
            }}
            accessibilityRole="button"
            accessibilityLabel="Back"
            style={styles.backRow}
          >
            <Icon name="chevron-back" size={18} color={colors.text} />
            <Text variant="callout" weight="600">
              Back
            </Text>
          </Pressable>
        ) : null}

        {subPage === null ? (
          <View testID="thread-info-sheet" style={{ gap: spacing.md }}>
            <View testID="thread-info-status" style={styles.statusRow}>
              <TeammateAvatar role={agentRole} name={agentName} size={22} />
              <Text variant="footnote" tone="secondary">
                {statusLabel}
              </Text>
            </View>

            {summary.plan && (summary.plan.steps?.length ?? 0) > 0 ? <CorePlanSteps plan={summary.plan} /> : null}

            <View style={[styles.menuGroup, { borderTopColor: colors.border }]}>
              <Pressable
                testID="thread-info-row-agent"
                onPress={() => {
                  handleClose();
                  onOpenAssignee();
                }}
                accessibilityRole="button"
                accessibilityLabel={`Agent, ${agentName}`}
                style={({ pressed }) => [styles.menuRow, { borderBottomColor: colors.border }, pressed && { opacity: 0.6 }]}
              >
                <Text variant="body" style={styles.menuLabel}>
                  Agent
                </Text>
                <Text variant="footnote" tone="secondary" numberOfLines={1}>
                  {agentName}
                </Text>
                <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
              </Pressable>

              <Pressable
                testID="thread-info-row-files"
                onPress={() => setSubPage("files")}
                accessibilityRole="button"
                accessibilityLabel={`Files, ${filesCount > 0 ? filesCount : "None"}`}
                style={({ pressed }) => [styles.menuRow, { borderBottomColor: colors.border }, pressed && { opacity: 0.6 }]}
              >
                <Text variant="body" style={styles.menuLabel}>
                  Files
                </Text>
                <Text variant="footnote" tone="secondary">
                  {filesCount > 0 ? String(filesCount) : "None"}
                </Text>
                <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
              </Pressable>

              <Pressable
                testID="thread-info-row-instructions"
                onPress={() => setSubPage("instructions")}
                accessibilityRole="button"
                accessibilityLabel="Full instructions"
                style={({ pressed }) => [styles.menuRow, { borderBottomColor: colors.border }, pressed && { opacity: 0.6 }]}
              >
                <Text variant="body" style={styles.menuLabel}>
                  Full instructions
                </Text>
                <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
              </Pressable>

              <Pressable
                testID="thread-info-row-settings"
                onPress={() => setSubPage("settings")}
                accessibilityRole="button"
                accessibilityLabel="Model, computer, alerts"
                style={({ pressed }) => [styles.menuRow, { borderBottomColor: colors.border }, pressed && { opacity: 0.6 }]}
              >
                <Text variant="body" style={styles.menuLabel}>
                  Model, computer, alerts
                </Text>
                <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
              </Pressable>
            </View>
          </View>
        ) : subPage === "files" ? (
          <View testID="thread-info-files-page" style={{ gap: spacing.md }}>
            {filesCount > 0 ? (
              <>
                {summary.outputs.length > 0 || summary.media.length > 0 ? (
                  <CoreOutputFiles files={summary.outputs} media={summary.media} onOpenFile={onOpenFile} />
                ) : null}
                {summary.prLinks.length > 0 ? (
                  <Section title="Links">
                    {summary.prLinks.map((link) => (
                      <ExternalLinkRow key={`${link.kind}:${link.ref}`} link={link} />
                    ))}
                  </Section>
                ) : null}
              </>
            ) : (
              <Text tone="secondary">No files yet.</Text>
            )}
            {pinnedCount > 0 && onOpenPins ? (
              <Section title="Pinned">
                <ListRow
                  title={`${pinnedCount} pinned`}
                  icon="bookmark-outline"
                  onPress={() => {
                    handleClose();
                    onOpenPins();
                  }}
                />
              </Section>
            ) : null}
          </View>
        ) : subPage === "instructions" ? (
          <View testID="thread-info-instructions-page" style={{ gap: spacing.sm }}>
            {editingBrief ? (
              <>
                <TextField
                  value={briefDraft}
                  onChangeText={setBriefDraft}
                  multiline
                  accessibilityLabel="Full instructions"
                  placeholder="What done looks like…"
                />
                <View style={styles.row}>
                  <Button
                    label="Save"
                    loading={savingBrief || apply.isPending}
                    onPress={() => {
                      const trimmed = briefDraft.trim();
                      setSavingBrief(true);
                      inBackground(
                        runCanonicalOrFallback(
                          () => api.threads.updateWork(room, { brief: trimmed || null }),
                          () => apply.mutate({ taskSet: { id: taskId, body: trimmed } }, { onSuccess: () => setEditingBrief(false) }),
                          () => setEditingBrief(false),
                        ).finally(() => setSavingBrief(false)),
                        "ThreadInfo: saveBrief",
                      );
                    }}
                  />
                  <Button label="Cancel" variant="plain" onPress={() => setEditingBrief(false)} />
                </View>
              </>
            ) : (
              <>
                {task?.body?.trim() ? (
                  <Text variant="body" tone="secondary" selectable>
                    {task.body.trim()}
                  </Text>
                ) : (
                  <Text tone="tertiary">No instructions yet.</Text>
                )}
                <Button
                  label="Edit instructions"
                  icon="create-outline"
                  variant="plain"
                  onPress={() => {
                    setBriefDraft(task?.body ?? "");
                    setEditingBrief(true);
                  }}
                />
              </>
            )}
          </View>
        ) : (
          <View testID="thread-info-settings-page" style={{ gap: spacing.lg }}>
            <Section title="Settings">
              {task && !isOwnerThread(task) && task.model ? <ListRow key="model" title="Model" subtitle={task.model} /> : null}
              <ListRow
                key="device"
                title="Computer"
                subtitle="Run on device"
                icon="laptop-outline"
                onPress={() => {
                  handleClose();
                  onRunOnDevice();
                }}
              />
              <ListRow
                key="alerts"
                title="Alerts"
                icon="notifications-outline"
                onPress={() => {
                  handleClose();
                  onOpenNotifications();
                }}
              />
              {summary.liveScreen ? (
                <ListRow
                  key="live-screen"
                  title="Live screen"
                  subtitle={summary.liveScreen.label}
                  icon="desktop-outline"
                  onPress={() => {
                    handleClose();
                    onOpenLiveScreen();
                  }}
                />
              ) : null}
              {(summary.budgetAllocatedCents ?? 0) > 0 ? (
                <ListRow
                  key="budget"
                  title="Budget"
                  subtitle={`$${((summary.budgetSpentCents ?? 0) / 100).toFixed(2)} / $${((summary.budgetAllocatedCents ?? 0) / 100).toFixed(2)}`}
                />
              ) : null}
              {pinnedCount > 0 && onOpenPins ? (
                <ListRow
                  key="pins"
                  title="Pinned messages"
                  subtitle={String(pinnedCount)}
                  icon="bookmark-outline"
                  onPress={() => {
                    handleClose();
                    onOpenPins();
                  }}
                />
              ) : null}
              {onOpenNodeDetails ? (
                <ListRow
                  key="node"
                  title="Node card and links"
                  icon="layers-outline"
                  onPress={() => {
                    handleClose();
                    onOpenNodeDetails();
                  }}
                />
              ) : null}
              {goal ? <ListRow key="goal" title="Goal" subtitle={goal.title} /> : null}
              {project ? <ListRow key="project" title="Project" subtitle={project.name} /> : null}
              {dueDay || deadlineDay ? (
                <ListRow
                  key="deadline"
                  title="Deadline"
                  subtitle={dueDay ? `${shortDate(dueDay)}${task?.hard ? ", hard" : ""}` : shortDate(deadlineDay!)}
                />
              ) : null}
              {task?.size ? <ListRow key="size" title="Size" subtitle={task.size} /> : null}
            </Section>

            {subtasks.length > 0 ? (
              <Section title="Sub-threads" count={subtasks.length}>
                {subtasks.map((sub) => (
                  <ListRow
                    key={sub.id}
                    title={sub.title}
                    subtitle={sub.plan ? `${sub.plan.done}/${sub.plan.total}` : sub.status}
                    icon="git-branch-outline"
                    onPress={() => {
                      handleClose();
                      onOpenRelatedTask(sub.id);
                    }}
                  />
                ))}
              </Section>
            ) : null}

            {task ? (
              <View style={{ gap: spacing.sm }}>
                {summary.state === "running" ? (
                  <Button label="Stop" icon="stop-circle-outline" variant="destructive" onPress={confirmStop} block />
                ) : null}
                {!isOwnerThread(task) &&
                ((summary.state === "ready" && !planComplete({ plan: summary.plan?.summary ?? task.plan })) ||
                  summary.state === "failed") ? (
                  <Button
                    label="Start now"
                    icon="play-circle-outline"
                    onPress={() => {
                      handleClose();
                      inBackground(
                        runCanonicalOrFallback(
                          () => api.threads.update(room, { start: true }),
                          () => apply.mutate({ taskStart: taskId }),
                        ),
                        "ThreadInfo: start",
                      );
                    }}
                    block
                  />
                ) : null}
                {open ? (
                  <Button
                    label="Archive"
                    icon="archive-outline"
                    variant="secondary"
                    onPress={() => {
                      handleClose();
                      inBackground(
                        runCanonicalOrFallback(
                          () => api.threads.update(room, { status: "archived" }),
                          () => actionsStore.getState().archive(taskId),
                        ),
                        "ThreadInfo: archive",
                      );
                    }}
                    block
                  />
                ) : null}
              </View>
            ) : null}
          </View>
        )}
      </ScrollView>
    </Sheet>
  );
}

export interface ThreadPlanSheetProps {
  visible: boolean;
  onClose: () => void;
  summary: ThreadPillSummary;
  loading?: boolean;
  onAnswer?: () => void;
}

/** Checklist drawer/sheet opened from the Thread Plan pill without leaving the conversation. */
export function ThreadPlanSheet({ visible, onClose, summary, loading = false }: ThreadPlanSheetProps) {
  const { spacing } = useTheme();
  const title = summary.planTotal > 0 ? `Plan · ${summary.planDone}/${summary.planTotal}` : "Plan";
  return (
    <Sheet visible={visible} title={title} onClose={onClose} right={{ label: "Done", onPress: onClose, strong: true }}>
      <ScrollView contentContainerStyle={{ padding: spacing.lg, gap: spacing.md }}>
        {summary.plan && (summary.plan.steps?.length ?? 0) > 0 ? (
          <CorePlanSteps plan={summary.plan} />
        ) : loading ? (
          <Loading label="Loading plan…" />
        ) : (
          <Text tone="secondary">No plan yet.</Text>
        )}
      </ScrollView>
    </Sheet>
  );
}

export interface ThreadOutputsDetailsSheetProps {
  visible: boolean;
  onClose: () => void;
  room: number;
  taskId: number;
  issue?: Issue;
  fullTask?: TaskPage;
  data?: OpenSecondState;
  summary: ThreadPillSummary;
  onOpenFile: (file: TaskArtifact) => void;
  onOpenRelatedTask: (taskId: number) => void;
  onRunOnDevice: () => void;
}

/** Outputs & Details sheet inside Thread mode: artifacts, PR links, brief, metadata, and lifecycle actions. */
export function ThreadOutputsDetailsSheet({
  visible,
  onClose,
  room,
  taskId,
  issue,
  fullTask,
  data,
  summary,
  onOpenFile,
  onOpenRelatedTask,
  onRunOnDevice,
}: ThreadOutputsDetailsSheetProps) {
  const { spacing } = useTheme();
  const queryClient = useQueryClient();
  const apply = useApplySettings();
  const [editingBrief, setEditingBrief] = useState(false);
  const [briefDraft, setBriefDraft] = useState("");
  const [savingBrief, setSavingBrief] = useState(false);

  const invalidateThread = () => {
    inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.thread(room) }), "ThreadSheets: thread");
    inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.allThreads }), "ThreadSheets: threads");
    inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.allStates }), "ThreadSheets: states");
    inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.task(taskId) }), "ThreadSheets: task");
  };

  const runCanonicalOrFallback = async (call: () => Promise<unknown>, fallback: () => void, onSuccess?: () => void) => {
    try {
      await call();
      invalidateThread();
      onSuccess?.();
    } catch (err) {
      if (isUnsupportedThreadRoute(err)) {
        fallback();
        return;
      }
      Alert.alert("Couldn't update thread", err instanceof Error ? err.message : "Try again.");
    }
  };

  const task = issue ? { ...issue, body: issue.body ?? fullTask?.body, artifacts: issue.artifacts ?? fullTask?.artifacts } : fullTask;

  const project = data?.ui?.hideProjects ? undefined : data?.projects?.find((p) => p.id === task?.pid);
  const goal = data?.ui?.hideGoals ? undefined : data?.goals?.find((g) => g.id === task?.goal);
  const dueDay = parseDay(task?.due);
  const deadlineDay = parseDay(task?.deadline);
  const open = task ? task.status !== "done" && task.status !== "canceled" : false;
  const hasOutputs = summary.outputs.length > 0 || summary.media.length > 0 || summary.prLinks.length > 0;
  const subtasks = (fullTask?.subtasks ?? []).filter((s) => s.status !== "canceled");

  const startBriefEdit = () => {
    setBriefDraft(task?.body ?? "");
    setEditingBrief(true);
  };

  const confirmStop = () => {
    Alert.alert("Stop work on this thread?", "It ends where it is; you can start it again later.", [
      { text: "Cancel", style: "cancel" },
      {
        text: "Stop",
        style: "destructive",
        onPress: () => {
          onClose();
          inBackground(
            runCanonicalOrFallback(
              () => api.threads.update(room, { stop: true }),
              () => apply.mutate({ taskStop: taskId }),
            ),
            "ThreadSheets: stop",
          );
        },
      },
    ]);
  };

  return (
    <Sheet visible={visible} title="Outputs & details" onClose={onClose} right={{ label: "Done", onPress: onClose, strong: true }}>
      <ScrollView contentContainerStyle={{ padding: spacing.lg, gap: spacing.lg }}>
        {hasOutputs ? (
          <View style={{ gap: spacing.sm }}>
            <SectionHeading>Outputs</SectionHeading>
            {summary.outputs.length > 0 || summary.media.length > 0 ? (
              <CoreOutputFiles files={summary.outputs} media={summary.media} onOpenFile={onOpenFile} />
            ) : null}
            {summary.prLinks.length > 0 ? (
              <Section title="Links">
                {summary.prLinks.map((link) => (
                  <ExternalLinkRow key={`${link.kind}:${link.ref}`} link={link} />
                ))}
              </Section>
            ) : null}
          </View>
        ) : null}

        <View style={{ gap: spacing.sm }}>
          <SectionHeading>Brief</SectionHeading>
          <View style={{ gap: spacing.sm }}>
            {editingBrief ? (
              <>
                <TextField
                  value={briefDraft}
                  onChangeText={setBriefDraft}
                  multiline
                  accessibilityLabel="Thread brief"
                  placeholder="What done looks like…"
                />
                <View style={styles.row}>
                  <Button
                    label="Save"
                    loading={savingBrief || apply.isPending}
                    onPress={() => {
                      const trimmed = briefDraft.trim();
                      setSavingBrief(true);
                      inBackground(
                        runCanonicalOrFallback(
                          () => api.threads.updateWork(room, { brief: trimmed || null }),
                          () => apply.mutate({ taskSet: { id: taskId, body: trimmed } }, { onSuccess: () => setEditingBrief(false) }),
                          () => setEditingBrief(false),
                        ).finally(() => setSavingBrief(false)),
                        "ThreadSheets: saveBrief",
                      );
                    }}
                  />
                  <Button label="Cancel" variant="plain" onPress={() => setEditingBrief(false)} />
                </View>
              </>
            ) : (
              <>
                {task?.body?.trim() ? <Collapsible text={task.body.trim()} lines={10} /> : <Text tone="tertiary">No brief yet.</Text>}
                <Button label="Edit brief" icon="create-outline" variant="plain" onPress={startBriefEdit} />
              </>
            )}
          </View>
        </View>

        <Section title="Details">
          {goal ? <ListRow key="goal" title="Goal" subtitle={goal.title} /> : null}
          {project ? <ListRow key="project" title="Project" subtitle={project.name} /> : null}
          {dueDay || deadlineDay ? (
            <ListRow
              key="deadline"
              title="Deadline"
              subtitle={dueDay ? `${shortDate(dueDay)}${task?.hard ? ", hard" : ""}` : shortDate(deadlineDay!)}
            />
          ) : null}
          {task?.size ? <ListRow key="size" title="Size" subtitle={task.size} /> : null}
          {task && !isOwnerThread(task) && task.model ? <ListRow key="model" title="Model" subtitle={task.model} /> : null}
          <ListRow
            key="device"
            title="Run on device"
            icon="laptop-outline"
            onPress={() => {
              onClose();
              onRunOnDevice();
            }}
          />
        </Section>

        {subtasks.length > 0 ? (
          <Section title="Sub-threads" count={subtasks.length}>
            {subtasks.map((sub) => (
              <ListRow
                key={sub.id}
                title={sub.title}
                subtitle={sub.plan ? `${sub.plan.done}/${sub.plan.total}` : sub.status}
                icon="git-branch-outline"
                onPress={() => {
                  onClose();
                  onOpenRelatedTask(sub.id);
                }}
              />
            ))}
          </Section>
        ) : null}

        {task ? (
          <View style={{ gap: spacing.sm }}>
            {summary.state === "running" ? (
              <Button label="Stop" icon="stop-circle-outline" variant="destructive" onPress={confirmStop} block />
            ) : null}
            {!isOwnerThread(task) &&
            ((summary.state === "ready" && !planComplete({ plan: summary.plan?.summary ?? task.plan })) || summary.state === "failed") ? (
              <Button
                label="Start now"
                icon="play-circle-outline"
                onPress={() => {
                  onClose();
                  inBackground(
                    runCanonicalOrFallback(
                      () => api.threads.update(room, { start: true }),
                      () => apply.mutate({ taskStart: taskId }),
                    ),
                    "ThreadSheets: start",
                  );
                }}
                block
              />
            ) : null}
            {open ? (
              <Button
                label="Archive"
                icon="archive-outline"
                variant="secondary"
                onPress={() => {
                  onClose();
                  inBackground(
                    runCanonicalOrFallback(
                      () => api.threads.update(room, { status: "archived" }),
                      () => actionsStore.getState().archive(taskId),
                    ),
                    "ThreadSheets: archive",
                  );
                }}
                block
              />
            ) : null}
          </View>
        ) : null}
      </ScrollView>
    </Sheet>
  );
}

function ExternalLinkRow({ link }: { link: TaskLink }) {
  const isPr = link.kind === "pr" || link.ref.toLowerCase().includes("/pull/");
  return (
    <ListRow
      icon={isPr ? "git-pull-request-outline" : "link-outline"}
      title={link.title ?? link.ref}
      subtitle={link.status ?? (link.title ? link.ref : undefined)}
      onPress={/^https?:\/\//i.test(link.ref) ? () => void Linking.openURL(link.ref).catch(() => undefined) : undefined}
      opens={false}
    />
  );
}

export interface ThreadDecisionInlineProps {
  room: number;
  taskId: number;
  decision: Decision;
  decideBy?: string | null;
  updated: string;
  artifacts: TaskArtifact[];
  expanded: boolean;
  onExpandedChange: (open: boolean) => void;
  /** When true, hides the docked overlay card above the composer (decision options are already inline in chat). */
  hideCard?: boolean;
}

/**
 * Compact inline decision card docked above the composer inside a Thread second-screen.
 * Quick answers apply directly in place without navigating away; "Details" opens the full DecisionPanel sheet.
 */
export function ThreadDecisionInline({
  room,
  taskId,
  decision,
  decideBy,
  updated,
  artifacts,
  expanded,
  onExpandedChange,
  hideCard = false,
}: ThreadDecisionInlineProps) {
  const theme = useTheme();
  const queryClient = useQueryClient();
  const { colors, warm, spacing } = theme;
  const ink = chatInk(theme);

  const answer = (choice: string) => {
    onExpandedChange(false);
    inBackground(
      (async () => {
        try {
          await api.threads.updateWork(room, { decideChoice: choice });
          inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.thread(room) }), "ThreadDecision: thread");
          inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.allThreads }), "ThreadDecision: threads");
          inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.allStates }), "ThreadDecision: states");
          inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.task(taskId) }), "ThreadDecision: task");
        } catch (err) {
          if (isUnsupportedThreadRoute(err)) {
            actionsStore.getState().decide(taskId, choice);
            return;
          }
          Alert.alert("Couldn't send decision", err instanceof Error ? err.message : "Try again.");
        }
      })(),
      "ThreadDecision: answer",
    );
  };

  return (
    <>
      {hideCard ? null : (
        <View testID="thread-inline-decision" style={[warmAssistantSurface(ink, false).surface, styles.decisionCard]}>
          <View style={styles.decisionHead}>
            <View style={[styles.dot, { backgroundColor: warm.sun }]} />
            <Text variant="footnote" weight="600" style={{ color: warm.waitingInk, flex: 1 }}>
              Needs you
            </Text>
            <Pressable
              testID="thread-inline-decision-details"
              onPress={() => onExpandedChange(true)}
              accessibilityRole="button"
              accessibilityLabel="Open full decision details"
              hitSlop={8}
            >
              <Text variant="footnote" weight="600" tone="accent">
                Details
              </Text>
            </Pressable>
          </View>
          <Text numberOfLines={2} style={[styles.question, { color: colors.text }]}>
            {decision.question}
          </Text>
          {(decision.options?.length ?? 0) > 0 ? (
            <View style={styles.options}>
              {(decision.options ?? []).slice(0, 3).map((option, idx) => {
                const recommended = decision.recommend === idx;
                return (
                  <Pressable
                    key={option}
                    testID={`thread-inline-option-${idx}`}
                    onPress={() => answer(option)}
                    accessibilityRole="button"
                    accessibilityLabel={recommended ? `${choiceLabel(option)}, recommended` : choiceLabel(option)}
                    style={({ pressed }) => [
                      styles.optionPill,
                      recommended
                        ? { backgroundColor: pressed ? warm.sunPressed : warm.sun }
                        : { backgroundColor: ink.card, borderWidth: 1, borderColor: ink.line2, opacity: pressed ? 0.7 : 1 },
                    ]}
                  >
                    <Text variant="footnote" weight="600" style={{ color: recommended ? warm.sunInk : colors.text }}>
                      {choiceLabel(option)}
                    </Text>
                  </Pressable>
                );
              })}
            </View>
          ) : null}
        </View>
      )}

      <Sheet
        visible={expanded}
        title="Decision"
        onClose={() => onExpandedChange(false)}
        right={{ label: "Close", onPress: () => onExpandedChange(false), strong: true }}
      >
        <ScrollView contentContainerStyle={{ padding: spacing.lg }}>
          <CoreDecisionSheetBody decision={decision} onAnswer={answer} />
        </ScrollView>
      </Sheet>
    </>
  );
}

const styles = StyleSheet.create({
  row: {
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
  },
  decisionCard: {
    paddingHorizontal: 14,
    paddingVertical: 12,
    gap: 8,
  },
  decisionHead: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
  },
  dot: {
    width: 7,
    height: 7,
    borderRadius: 4,
  },
  question: {
    fontSize: 15,
    lineHeight: 20,
    fontWeight: "600",
    letterSpacing: -0.2,
  },
  options: {
    flexDirection: "row",
    flexWrap: "wrap",
    gap: 8,
  },
  optionPill: {
    minHeight: 36,
    borderRadius: 999,
    paddingHorizontal: 14,
    alignItems: "center",
    justifyContent: "center",
  },
  backRow: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    minHeight: 40,
    marginLeft: -4,
  },
  statusRow: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
  },
  menuGroup: {
    borderTopWidth: StyleSheet.hairlineWidth,
  },
  menuRow: {
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    minHeight: 52,
    borderBottomWidth: StyleSheet.hairlineWidth,
  },
  menuLabel: {
    flex: 1,
  },
});
