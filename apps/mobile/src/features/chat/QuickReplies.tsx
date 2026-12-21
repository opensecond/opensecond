import { Pressable, StyleSheet, View } from "react-native";
import type { SuggestedReply } from "@/api";
import { useTheme } from "@/theme";
import { Text } from "@/ui";
import { chatInk } from "./chatCard";
import { quickReplyText } from "./quickReplyChips";

export interface QuickRepliesProps {
  replies: readonly SuggestedReply[];
  onPick: (text: string) => void;
}

/** One-tap answers under the room's newest reply: outlined pills as the frames' "Not yet"; a tap sends the chip's message. */
export function QuickReplies({ replies, onPick }: QuickRepliesProps) {
  const theme = useTheme();
  const { colors, spacing } = theme;
  const ink = chatInk(theme);
  return (
    <View testID="quick-replies" accessibilityLabel="Quick replies" style={[styles.row, { gap: spacing.sm, paddingTop: spacing.xs }]}>
      {replies.map((reply) => (
        <Pressable
          key={reply.label}
          accessibilityRole="button"
          accessibilityHint="Sends this as your reply"
          onPress={() => onPick(quickReplyText(reply))}
          style={({ pressed }) => [styles.pill, { borderColor: ink.line2, backgroundColor: pressed ? ink.card2 : ink.card }]}
        >
          <Text numberOfLines={1} style={[styles.words, { color: colors.text }]}>
            {reply.label}
          </Text>
        </Pressable>
      ))}
    </View>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", flexWrap: "wrap" },
  pill: { borderWidth: 1, borderRadius: 999, minHeight: 42, paddingHorizontal: 18, justifyContent: "center", maxWidth: "100%" },
  words: { fontSize: 15, lineHeight: 20, fontWeight: "500" },
});
