import { Pressable, StyleSheet, View } from "react-native";
import type { AnchorThread } from "@/api";
import { useTheme } from "@/theme";
import { Icon, TeammateAvatar, Text, castRoleFor } from "@/ui";
import { anchorWhisper, formatAnchorSummary } from "./threadSummary";

export interface AnchorThreadLineProps {
  thread: AnchorThread;
  /** Which side of the conversation its message sits on; the whisper itself is centred either way. */
  align?: "left" | "right";
  onOpen: (room: number) => void;
}

/**
 * A task thread under the message that started it, as a quiet whisper in the middle of the conversation:
 * "Working on · (face) Billing PR (4/5) ›" in small muted words, its unread count in an ink pill. A tap opens the thread.
 */
export function AnchorThreadLine({ thread, onOpen }: AnchorThreadLineProps) {
  const { colors } = useTheme();
  const unread = (thread.unread ?? 0) > 0;
  const summary = formatAnchorSummary(thread);
  const whisper = anchorWhisper(thread);
  return (
    <Pressable
      testID={`anchor-thread-${thread.room}`}
      onPress={() => onOpen(thread.room)}
      accessibilityRole="button"
      accessibilityLabel={unread ? `${summary}, ${thread.unread} unread` : summary}
      accessibilityHint="Opens this task thread"
      hitSlop={6}
      style={({ pressed }) => [styles.row, { opacity: pressed ? 0.6 : 1 }]}
    >
      <Text numberOfLines={1} style={[styles.words, { color: colors.textSecondary }]}>
        {whisper.lead}
      </Text>
      <TeammateAvatar role={castRoleFor({ id: thread.room, name: thread.title })} name={thread.title} size={20} />
      <Text numberOfLines={1} style={[styles.words, styles.shrink, { color: unread ? colors.text : colors.textSecondary }]}>
        {whisper.title}
      </Text>
      {unread ? (
        <View style={[styles.badge, { backgroundColor: colors.text }]}>
          <Text variant="caption" weight="600" style={{ color: colors.background }}>
            {thread.unread}
          </Text>
        </View>
      ) : null}
      <Icon name="chevron-forward" size={14} color={colors.textTertiary} />
    </Pressable>
  );
}

const styles = StyleSheet.create({
  // The frames' whisper: centred, 30 high, 13.5/500 muted words with a 20pt face among them.
  row: { flexDirection: "row", alignItems: "center", alignSelf: "center", gap: 6, minHeight: 30, maxWidth: "92%" },
  words: { fontSize: 13.5, lineHeight: 18, fontWeight: "500" },
  shrink: { flexShrink: 1 },
  badge: { paddingHorizontal: 6, paddingVertical: 1, borderRadius: 999 },
});
