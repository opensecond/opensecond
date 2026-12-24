import { useState } from "react";
import { Pressable, StyleSheet, TextInput, View } from "react-native";
import Animated, { FadeIn, FadeOut, LinearTransition, useReducedMotion } from "react-native-reanimated";
import type { QueuedMessage } from "@/api";
import { MOTION, useTheme } from "@/theme";
import { Icon, Text } from "@/ui";

export interface QueuedTrayProps {
  items: readonly QueuedMessage[];
  onRunNow: (messageId: number) => void;
  onCancel: (messageId: number) => void;
  /** Saves a queued message's new text; rejects when the server refuses it. */
  onEdit: (messageId: number, text: string) => Promise<void>;
  busy?: boolean;
}

/** What the editor starts from: the message's whole text (older servers send only the preview). */
export function queuedDraft(item: QueuedMessage): string {
  return item.fullText ?? item.text;
}

/** Whether `draft` changes what the queued message says: an unchanged one is not sent. */
export function editChanges(item: QueuedMessage, draft: string): boolean {
  return draft !== queuedDraft(item);
}

/**
 * Compact tray above the composer showing messages queued behind the active turn. A queued message
 * shows only here until its turn starts; Edit changes its text in place, leaving the composer's draft
 * alone.
 */
export function QueuedTray({ items, onRunNow, onCancel, onEdit, busy = false }: QueuedTrayProps) {
  const { colors, radius, spacing } = useTheme();
  const reduced = useReducedMotion();
  const [editing, setEditing] = useState<{ id: number; draft: string } | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  if (items.length === 0) return null;

  const discard = () => {
    setEditing(null);
    setError(null);
  };
  const save = (item: QueuedMessage, draft: string) => {
    if (!editChanges(item, draft)) {
      discard();
      return;
    }
    setSaving(true);
    onEdit(item.id, draft)
      .then(discard)
      .catch((cause: unknown) => setError(cause instanceof Error && cause.message ? cause.message : "Not saved"))
      .finally(() => setSaving(false));
  };

  return (
    <Animated.View
      layout={reduced ? undefined : LinearTransition.duration(MOTION.base)}
      entering={reduced ? undefined : FadeIn.duration(MOTION.fast)}
      exiting={reduced ? undefined : FadeOut.duration(MOTION.fast)}
      style={{ gap: spacing.xs }}
    >
      {items.map((item) => {
        const snippet = item.text.trim() === "" ? "Attachment" : item.text;
        const isEditing = editing?.id === item.id;
        const rowStyle = [
          styles.row,
          {
            backgroundColor: colors.surface,
            borderColor: colors.border,
            borderRadius: radius.md,
            paddingHorizontal: spacing.sm + 2,
            paddingVertical: spacing.xs + 2,
            gap: spacing.sm,
          },
        ];
        if (isEditing) {
          return (
            <View key={item.id} style={[rowStyle, styles.editing]} testID={`queued-edit-${item.id}`}>
              <TextInput
                value={editing.draft}
                onChangeText={(draft) => setEditing({ id: item.id, draft })}
                autoFocus
                multiline
                editable={!saving}
                submitBehavior="submit"
                returnKeyType="done"
                onSubmitEditing={() => save(item, editing.draft)}
                onKeyPress={(e) => {
                  if (e.nativeEvent.key === "Escape") discard();
                }}
                accessibilityLabel="Edit queued message"
                placeholderTextColor={colors.textTertiary}
                style={[
                  styles.input,
                  { color: colors.text, borderColor: colors.border, backgroundColor: colors.background, borderRadius: radius.sm },
                ]}
              />
              <View style={[styles.editActions, { gap: spacing.sm }]}>
                {error ? (
                  <Text variant="caption" tone="danger" style={styles.snippet} numberOfLines={2}>
                    {error}
                  </Text>
                ) : (
                  <View style={styles.snippet} />
                )}
                <Pressable
                  onPress={discard}
                  disabled={saving}
                  hitSlop={8}
                  accessibilityRole="button"
                  accessibilityLabel="Discard edit"
                  style={({ pressed }) => [styles.action, pressed && styles.pressed]}
                >
                  <Text variant="caption" tone="secondary" weight="600">
                    Cancel
                  </Text>
                </Pressable>
                <Pressable
                  onPress={() => save(item, editing.draft)}
                  disabled={saving}
                  hitSlop={8}
                  accessibilityRole="button"
                  accessibilityLabel="Save edit"
                  style={({ pressed }) => [styles.action, pressed && styles.pressed, saving && styles.disabled]}
                >
                  <Text variant="caption" tone="accent" weight="600">
                    Save
                  </Text>
                </Pressable>
              </View>
            </View>
          );
        }
        return (
          <View key={item.id} style={rowStyle}>
            <View style={[styles.badge, { backgroundColor: colors.surfaceRaised }]}>
              <Text variant="caption" tone="secondary" weight="600">
                Queued
              </Text>
            </View>
            <Text variant="footnote" style={styles.snippet} numberOfLines={1}>
              {snippet}
            </Text>
            <Pressable
              onPress={() => {
                setError(null);
                setEditing({ id: item.id, draft: queuedDraft(item) });
              }}
              disabled={busy}
              hitSlop={8}
              accessibilityRole="button"
              accessibilityLabel={`Edit queued message: ${snippet}`}
              style={({ pressed }) => [styles.action, pressed && styles.pressed, busy && styles.disabled]}
            >
              <Icon name="pencil" size={15} color={colors.textSecondary} />
            </Pressable>
            <Pressable
              onPress={() => onRunNow(item.id)}
              disabled={busy}
              hitSlop={8}
              accessibilityRole="button"
              accessibilityLabel={`Run queued message now: ${snippet}`}
              style={({ pressed }) => [styles.action, pressed && styles.pressed, busy && styles.disabled]}
            >
              <Text variant="caption" tone="accent" weight="600">
                Run now
              </Text>
            </Pressable>
            <Pressable
              onPress={() => onCancel(item.id)}
              disabled={busy}
              hitSlop={10}
              accessibilityRole="button"
              accessibilityLabel={`Remove queued message: ${snippet}`}
              style={({ pressed }) => [styles.close, pressed && styles.pressed, busy && styles.disabled]}
            >
              <Icon name="close" size={16} color={colors.textSecondary} />
            </Pressable>
          </View>
        );
      })}
    </Animated.View>
  );
}

const styles = StyleSheet.create({
  row: {
    flexDirection: "row",
    alignItems: "center",
    borderWidth: StyleSheet.hairlineWidth,
  },
  editing: {
    flexDirection: "column",
    alignItems: "stretch",
  },
  editActions: {
    flexDirection: "row",
    alignItems: "center",
  },
  input: {
    borderWidth: StyleSheet.hairlineWidth,
    paddingHorizontal: 10,
    paddingVertical: 6,
    fontSize: 14,
    maxHeight: 140,
  },
  badge: {
    borderRadius: 999,
    paddingHorizontal: 8,
    paddingVertical: 2,
  },
  snippet: {
    flex: 1,
    minWidth: 0,
  },
  action: {
    paddingHorizontal: 6,
    paddingVertical: 4,
  },
  close: {
    width: 24,
    height: 24,
    alignItems: "center",
    justifyContent: "center",
  },
  pressed: { opacity: 0.6 },
  disabled: { opacity: 0.5 },
});
