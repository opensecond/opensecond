import { useState } from "react";
import { Pressable, ScrollView, StyleSheet, View } from "react-native";
import type { LivePlanItem, RoomContextUsage } from "@/api";
import { useTheme } from "@/theme";
import { Icon, Segmented, Sheet, Text } from "@/ui";
import type { RoomThread } from "./roomThreads";
import {
  THREADS_CONTEXT_TABS,
  contextFacts,
  inlinePlan,
  threadLine,
  workingThread,
  type InlineStep,
  type ThreadsContextTab,
} from "./threadsContext";

export interface ThreadsContextSheetProps {
  visible: boolean;
  onClose: () => void;
  threads: readonly RoomThread[];
  /** The live turn's plan: drawn as a checklist under the thread working now. */
  plan: readonly LivePlanItem[] | null | undefined;
  usage: RoomContextUsage | null | undefined;
  space?: string | null;
  agents?: readonly string[];
  onOpenThread: (thread: RoomThread) => void;
  initialTab?: ThreadsContextTab;
}

/**
 * The room's sheet, [Threads | Context], as the desktop's right pane: its threads (the working one first, with its plan
 * ticking as a checklist inline; a sun dot on any waiting on you), and what the conversation holds in mind.
 */
export function ThreadsContextSheet({
  visible,
  onClose,
  threads,
  plan,
  usage,
  space,
  agents,
  onOpenThread,
  initialTab = "threads",
}: ThreadsContextSheetProps) {
  const { spacing } = useTheme();
  const [tab, setTab] = useState<ThreadsContextTab>(initialTab);
  // Closed, it opens on its first side again next time.
  const close = () => {
    setTab(initialTab);
    onClose();
  };
  const working = workingThread(threads);
  const steps = inlinePlan(plan);
  const facts = contextFacts({ usage, space, agents });
  return (
    <Sheet visible={visible} title="This conversation" onClose={close} right={{ label: "Done", onPress: close, strong: true }}>
      <View style={{ paddingHorizontal: spacing.lg, paddingBottom: spacing.sm }}>
        <Segmented<ThreadsContextTab>
          accessibilityLabel="Threads or context"
          value={tab}
          options={THREADS_CONTEXT_TABS}
          onChange={setTab}
        />
      </View>
      <ScrollView
        testID={`threads-context-${tab}`}
        contentContainerStyle={{ paddingHorizontal: spacing.lg, paddingBottom: spacing.lg, gap: spacing.sm }}
      >
        {tab === "threads" ? (
          threads.length === 0 ? (
            <Text tone="secondary">No threads are working here now.</Text>
          ) : (
            threads.map((t) => <ThreadCard key={t.id} thread={t} steps={t === working ? steps : []} onPress={() => onOpenThread(t)} />)
          )
        ) : facts.length === 0 ? (
          <Text tone="secondary">Nothing to show yet: it fills in as the conversation goes.</Text>
        ) : (
          facts.map((f) => (
            <View key={f.label} style={{ gap: 2, paddingVertical: spacing.xs }}>
              <Text variant="caption" tone="tertiary">
                {f.label}
              </Text>
              <Text variant="callout">{f.value}</Text>
            </View>
          ))
        )}
      </ScrollView>
    </Sheet>
  );
}

function ThreadCard({ thread, steps, onPress }: { thread: RoomThread; steps: readonly InlineStep[]; onPress: () => void }) {
  const { colors, spacing, radius, warm, borderWidth } = useTheme();
  const line = threadLine(thread);
  return (
    <Pressable
      testID={`thread-card-${thread.id}`}
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={[thread.title, line].filter(Boolean).join(", ")}
      style={({ pressed }) => [
        styles.card,
        {
          padding: spacing.md,
          gap: spacing.xs,
          borderRadius: radius.lg,
          borderWidth,
          borderColor: colors.borderDefault,
          backgroundColor: pressed ? colors.surfaceL3 : colors.surface,
        },
      ]}
    >
      <View style={[styles.row, { gap: spacing.sm }]}>
        {thread.waiting ? <View style={[styles.dot, { backgroundColor: warm.sun }]} /> : null}
        {thread.running ? <View style={[styles.dot, { backgroundColor: colors.working }]} /> : null}
        <Text variant="headline" numberOfLines={1} style={styles.flex}>
          {thread.title}
        </Text>
      </View>
      {line ? (
        <Text variant="footnote" tone="secondary" numberOfLines={2}>
          {line}
        </Text>
      ) : null}
      {steps.length > 0 ? (
        <View testID="thread-inline-plan" accessibilityRole="list" style={{ gap: 4, paddingTop: spacing.xs }}>
          {steps.map((s) => (
            <View
              key={s.id}
              style={[styles.row, { gap: spacing.sm }]}
              accessibilityLabel={`${s.title}, ${s.mark === "doing" ? "on it now" : s.mark}`}
            >
              <Icon
                name={
                  s.mark === "done"
                    ? "checkmark-circle"
                    : s.mark === "failed"
                      ? "close-circle"
                      : s.mark === "doing"
                        ? "radio-button-on"
                        : "radio-button-off"
                }
                size={16}
                color={
                  s.mark === "done"
                    ? colors.done
                    : s.mark === "failed"
                      ? colors.danger
                      : s.mark === "doing"
                        ? colors.working
                        : colors.textTertiary
                }
              />
              <Text
                variant="footnote"
                tone={s.mark === "todo" || s.mark === "skipped" ? "secondary" : "primary"}
                weight={s.mark === "doing" ? "600" : "400"}
                numberOfLines={2}
                style={[styles.flex, s.mark === "skipped" && styles.struck]}
              >
                {s.title}
              </Text>
            </View>
          ))}
        </View>
      ) : null}
    </Pressable>
  );
}

const styles = StyleSheet.create({
  flex: { flex: 1 },
  card: {},
  row: { flexDirection: "row", alignItems: "center" },
  dot: { width: 8, height: 8, borderRadius: 4 },
  struck: { textDecorationLine: "line-through" },
});
