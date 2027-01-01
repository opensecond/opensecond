import { useState } from "react";
import { ActivityIndicator, Linking, Pressable, ScrollView, StyleSheet, View } from "react-native";
import { useAccountAuth } from "@/account/accountStatus";
import { OPENSECOND_DOWNLOAD_URL } from "@/config";
import { accountConfig } from "@/config/account";
import { useEmberTint } from "@/features/ember/useEmberTint";
import { inBackground } from "@/log";
import { liteStore, syncQueueStore } from "@/services";
import { useDiary, useLite, useSyncQueue } from "@/state/hooks";
import { pendingSyncCount, type QueuedCaptureItem } from "@/state/syncQueue";
import { useTheme } from "@/theme";
import { Button, Card, Face, Icon, Markdown, Section, SuggestionChips, Text, TextField } from "@/ui";

export interface EmberLiteViewProps {
  mode: "mobileFirst" | "asleep";
  homeName: string;
  topInset: number;
  bottomInset: number;
  onQuickNote?: () => void;
  onOpenDevices: () => void;
  onLinkComputer: () => void;
  onOpenAccount: () => void;
  onStarter?: (text: string) => void;
}

const STARTERS = [
  "Help me outline what to focus on today",
  "Turn a rough idea into concrete action items",
  "Draft a concise update message",
];

/**
 * Stateless Ember Lite view shown in Chat when Home is asleep (and no cached Home chat is loaded) or when using
 * OpenSecond phone-first before linking a computer. Supports stateless chat + durable on-device note/task capture.
 */
export function EmberLiteView({
  mode,
  homeName,
  topInset,
  bottomInset,
  onQuickNote,
  onOpenDevices,
  onLinkComputer,
  onOpenAccount,
  onStarter,
}: EmberLiteViewProps) {
  const { colors, radius, spacing } = useTheme();
  const tint = useEmberTint();
  const accountAuth = useAccountAuth();
  const messages = useLite((s) => s.messages);
  const sending = useLite((s) => s.sending);
  const error = useLite((s) => s.error);
  const errorKind = useLite((s) => s.errorKind);
  const queueItems = useSyncQueue((s) => s.items);
  const diaryBook = useDiary((s) => s.book);
  const queuedCount = pendingSyncCount(queueItems, diaryBook);

  const [addingTask, setAddingTask] = useState(false);
  const [taskDraft, setTaskDraft] = useState("");
  const [justQueued, setJustQueued] = useState<string | null>(null);

  const saveTask = () => {
    const trimmed = taskDraft.trim();
    if (!trimmed) return;
    const item = syncQueueStore.getState().enqueue("task", trimmed);
    if (item) {
      setTaskDraft("");
      setAddingTask(false);
      setJustQueued(item.text);
    }
  };

  const openDownload = () => inBackground(Linking.openURL(OPENSECOND_DOWNLOAD_URL), "EmberLiteView: download");
  const syncDestination = mode === "asleep" ? homeName : "your Home computer";

  return (
    <ScrollView
      keyboardShouldPersistTaps="handled"
      contentContainerStyle={{
        paddingTop: topInset + spacing.xl,
        paddingBottom: bottomInset + spacing.xl,
        paddingHorizontal: spacing.lg,
        gap: spacing.lg,
        flexGrow: 1,
      }}
      scrollIndicatorInsets={{ top: topInset, bottom: bottomInset }}
    >
      <View style={[styles.hero, { gap: spacing.sm }]}>
        <Face size={60} tint={tint} />
        <Text variant="title" align="center">
          Ember Lite
        </Text>
        <Text variant="callout" tone="secondary" align="center" style={styles.heroCopy}>
          {mode === "asleep"
            ? `${homeName} is asleep. Chat statelessly here, or capture notes and tasks that sync automatically when ${homeName} wakes.`
            : "Start immediately on your phone. Capture notes and tasks anytime, and link a computer later for full tools."}
        </Text>
      </View>

      <View style={[styles.quickRow, { gap: spacing.sm }]}>
        {onQuickNote ? (
          <View style={styles.quickBtn}>
            <Button label="Quick note" icon="create-outline" variant="secondary" onPress={onQuickNote} block />
          </View>
        ) : null}
        <View style={styles.quickBtn}>
          <Button
            label={addingTask ? "Cancel task" : "Capture task"}
            icon={addingTask ? "close" : "checkbox-outline"}
            variant="secondary"
            onPress={() => {
              setAddingTask((prev) => !prev);
              setJustQueued(null);
            }}
            block
          />
        </View>
      </View>

      {addingTask ? (
        <Card accent={colors.accent}>
          <Text variant="headline">Queue a task for {syncDestination}</Text>
          <TextField
            value={taskDraft}
            onChangeText={setTaskDraft}
            placeholder="What needs doing?"
            accessibilityLabel="Task title to queue"
            autoFocus
            returnKeyType="done"
            onSubmitEditing={saveTask}
          />
          <Button label="Queue task" icon="add" onPress={saveTask} disabled={taskDraft.trim() === ""} block />
        </Card>
      ) : null}

      {justQueued ? (
        <View
          style={[
            styles.queuedNotice,
            {
              backgroundColor: colors.surface,
              borderColor: colors.border,
              borderRadius: radius.md,
              paddingHorizontal: spacing.md,
              paddingVertical: spacing.sm,
              gap: spacing.xs,
            },
          ]}
        >
          <Icon name="checkmark-circle" size={16} color={colors.done} />
          <Text variant="footnote" tone="secondary" style={styles.fill} numberOfLines={2}>
            Saved “{justQueued}” — syncs to {syncDestination} automatically.
          </Text>
        </View>
      ) : null}

      {queuedCount > 0 ? (
        <QueuedCapturesSummary
          items={queueItems}
          totalCount={queuedCount}
          syncDestination={syncDestination}
          onRemove={(id) => syncQueueStore.getState().remove(id)}
        />
      ) : null}

      {error ? (
        <Card accent={errorKind === "auth" ? colors.accent : colors.warning}>
          <Text variant="callout" tone={errorKind === "auth" ? "primary" : "warning"}>
            {error}
          </Text>
          <View style={[styles.quickRow, { gap: spacing.sm }]}>
            {errorKind === "auth" && accountConfig && !accountAuth.isSignedIn ? (
              <View style={styles.quickBtn}>
                <Button label="Sign in" icon="person-circle-outline" onPress={onOpenAccount} block />
              </View>
            ) : null}
            <Button label="Dismiss" variant="plain" onPress={() => liteStore.getState().dismissError()} />
          </View>
        </Card>
      ) : null}

      {messages.length === 0 ? (
        <View style={{ gap: spacing.md }}>
          <Text variant="caption" tone="tertiary" style={{ textAlign: "center" }}>
            Stateless chat · nothing saved after you clear or close
          </Text>
          {onStarter ? <SuggestionChips suggestions={STARTERS} onPick={onStarter} /> : null}
        </View>
      ) : (
        <View style={{ gap: spacing.md }}>
          <View style={styles.sessionHeader}>
            <Text variant="caption" tone="tertiary">
              Stateless Ember Lite session
            </Text>
            <Pressable
              onPress={() => liteStore.getState().clear()}
              hitSlop={8}
              accessibilityRole="button"
              accessibilityLabel="Clear Ember Lite messages"
            >
              <Text variant="caption" tone="accent" weight="600">
                Clear
              </Text>
            </Pressable>
          </View>
          {messages.map((msg) =>
            msg.role === "user" ? (
              <View
                key={msg.id}
                style={[
                  styles.userBubble,
                  {
                    backgroundColor: colors.accent,
                    borderRadius: radius.lg,
                    paddingHorizontal: spacing.md,
                    paddingVertical: spacing.sm + 2,
                  },
                ]}
              >
                <Text style={{ color: colors.onAccent }}>{msg.text}</Text>
              </View>
            ) : (
              <View
                key={msg.id}
                style={[
                  styles.assistantBubble,
                  {
                    backgroundColor: colors.surface,
                    borderColor: colors.border,
                    borderRadius: radius.lg,
                    paddingHorizontal: spacing.md,
                    paddingVertical: spacing.sm + 2,
                  },
                ]}
              >
                <Markdown text={msg.text} variant="body" split />
              </View>
            ),
          )}
          {sending ? (
            <View
              style={[
                styles.assistantBubble,
                styles.thinkingRow,
                {
                  backgroundColor: colors.surface,
                  borderColor: colors.border,
                  borderRadius: radius.lg,
                  paddingHorizontal: spacing.md,
                  paddingVertical: spacing.sm,
                  gap: spacing.sm,
                },
              ]}
            >
              <ActivityIndicator size="small" color={colors.accent} />
              <Text variant="callout" tone="secondary">
                Ember Lite is thinking…
              </Text>
            </View>
          ) : null}
        </View>
      )}

      {mode === "asleep" ? (
        <Pressable
          onPress={onOpenDevices}
          accessibilityRole="button"
          accessibilityLabel="Add an always-on computer in Devices"
          style={({ pressed }) => ({
            backgroundColor: colors.surface,
            borderColor: colors.border,
            borderWidth: StyleSheet.hairlineWidth,
            borderRadius: radius.lg,
            padding: spacing.md,
            flexDirection: "row",
            alignItems: "center",
            gap: spacing.sm,
            opacity: pressed ? 0.75 : 1,
          })}
        >
          <Icon name="hardware-chip-outline" size={20} color={colors.accent} />
          <Text variant="footnote" tone="secondary" style={styles.fill}>
            Tip: Add an always-on computer in Devices so Ember stays awake with full tools when {homeName} sleeps.
          </Text>
          <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
        </Pressable>
      ) : (
        <Card>
          <Text variant="headline">Want full tools &amp; background tasks?</Text>
          <Text variant="callout" tone="secondary">
            Install OpenSecond on a Mac, Windows, or Linux computer, then link it to sync your queued notes and tasks.
          </Text>
          <Button label="Link a computer" icon="qr-code-outline" variant="secondary" onPress={onLinkComputer} block />
          <Button label="Download for computer" icon="download-outline" variant="plain" onPress={openDownload} />
        </Card>
      )}
    </ScrollView>
  );
}

function QueuedCapturesSummary({
  items,
  totalCount,
  syncDestination,
  onRemove,
}: {
  items: readonly QueuedCaptureItem[];
  totalCount: number;
  syncDestination: string;
  onRemove: (id: string) => void;
}) {
  const { colors, spacing } = useTheme();
  return (
    <Section
      title={`Queued for ${syncDestination}`}
      count={totalCount}
      footer="Stored safely on this phone and flushed automatically when Home is online."
    >
      {items.slice(0, 4).map((item) => (
        <View
          key={item.id}
          style={{
            flexDirection: "row",
            alignItems: "center",
            gap: spacing.sm,
            paddingHorizontal: spacing.lg,
            paddingVertical: spacing.sm + 2,
          }}
        >
          <Icon name={item.kind === "task" ? "checkbox-outline" : "create-outline"} size={18} color={colors.textSecondary} />
          <View style={styles.fill}>
            <Text variant="callout" numberOfLines={2}>
              {item.text}
            </Text>
            <Text variant="caption" tone={item.status === "failed" ? "danger" : "tertiary"}>
              {item.status === "failed"
                ? (item.lastError ?? "Refused")
                : item.kind === "task"
                  ? "Task · waiting to sync"
                  : "Note · waiting to sync"}
            </Text>
          </View>
          <Pressable
            onPress={() => onRemove(item.id)}
            hitSlop={8}
            accessibilityRole="button"
            accessibilityLabel={`Remove queued ${item.kind}`}
          >
            <Icon name="close" size={16} color={colors.textTertiary} />
          </Pressable>
        </View>
      ))}
      {totalCount > items.length ? (
        <View style={{ paddingHorizontal: spacing.lg, paddingVertical: spacing.sm }}>
          <Text variant="caption" tone="secondary">
            +{totalCount - items.length} quick {totalCount - items.length === 1 ? "note" : "notes"} in Diary outbox
          </Text>
        </View>
      ) : null}
    </Section>
  );
}

/**
 * Compact stateless Ember Lite replies tray shown above the Chat Composer when cached Home messages are visible on
 * screen while Home is asleep.
 */
export function LiteRepliesTray({ onOpenAccount }: { onOpenAccount: () => void }) {
  const { colors, radius, spacing } = useTheme();
  const accountAuth = useAccountAuth();
  const messages = useLite((s) => s.messages);
  const sending = useLite((s) => s.sending);
  const error = useLite((s) => s.error);
  const errorKind = useLite((s) => s.errorKind);
  if (messages.length === 0 && !sending && !error) return null;

  return (
    <View
      style={{
        backgroundColor: colors.surface,
        borderColor: colors.border,
        borderWidth: StyleSheet.hairlineWidth,
        borderRadius: radius.lg,
        padding: spacing.md,
        gap: spacing.sm,
        maxHeight: 220,
      }}
    >
      <View style={styles.sessionHeader}>
        <Text variant="caption" weight="600" tone="secondary">
          Ember Lite (stateless)
        </Text>
        {messages.length > 0 ? (
          <Pressable
            onPress={() => liteStore.getState().clear()}
            hitSlop={8}
            accessibilityRole="button"
            accessibilityLabel="Clear Ember Lite chat"
          >
            <Text variant="caption" tone="accent">
              Clear
            </Text>
          </Pressable>
        ) : null}
      </View>
      {error ? (
        <View style={{ gap: spacing.xs }}>
          <Text variant="footnote" tone={errorKind === "auth" ? "primary" : "warning"}>
            {error}
          </Text>
          {errorKind === "auth" && accountConfig && !accountAuth.isSignedIn ? (
            <Button label="Sign in" variant="secondary" onPress={onOpenAccount} />
          ) : null}
        </View>
      ) : null}
      <ScrollView nestedScrollEnabled style={{ maxHeight: 150 }} contentContainerStyle={{ gap: spacing.xs }}>
        {messages.slice(-4).map((msg) => (
          <View
            key={msg.id}
            style={{
              alignSelf: msg.role === "user" ? "flex-end" : "flex-start",
              backgroundColor: msg.role === "user" ? colors.accentSoft : colors.surfaceRaised,
              borderRadius: radius.md,
              paddingHorizontal: spacing.sm + 2,
              paddingVertical: spacing.xs + 2,
              maxWidth: "92%",
            }}
          >
            <Text variant="footnote">{msg.text}</Text>
          </View>
        ))}
        {sending ? (
          <View style={[styles.thinkingRow, { gap: spacing.xs }]}>
            <ActivityIndicator size="small" color={colors.accent} />
            <Text variant="footnote" tone="secondary">
              Ember Lite is thinking…
            </Text>
          </View>
        ) : null}
      </ScrollView>
    </View>
  );
}

const styles = StyleSheet.create({
  hero: { alignItems: "center", paddingTop: 4 },
  heroCopy: { maxWidth: 320 },
  quickRow: { flexDirection: "row", alignItems: "center" },
  quickBtn: { flex: 1 },
  queuedNotice: { flexDirection: "row", alignItems: "center", borderWidth: StyleSheet.hairlineWidth },
  fill: { flex: 1 },
  sessionHeader: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  userBubble: { alignSelf: "flex-end", maxWidth: "85%" },
  assistantBubble: { alignSelf: "flex-start", maxWidth: "92%", borderWidth: StyleSheet.hairlineWidth },
  thinkingRow: { flexDirection: "row", alignItems: "center" },
});
