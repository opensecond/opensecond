import { StyleSheet, View } from "react-native";
import { daysFromToday, parseInstant, shortDate, weekdayClock } from "@/format/time";
import { useTheme } from "@/theme";
import { Text } from "@/ui";
import { useWarmChat } from "./warmChat";

export interface ColdOpenPreviewProps {
  roomName?: string | null;
  last?: string | null;
  lastAt?: string | null;
  lastMine?: boolean;
  authorName?: string | null;
}

function formatPreviewTime(at?: string | null): string | null {
  const d = parseInstant(at);
  if (!d) return null;
  const days = daysFromToday(d);
  if (days === 0) return d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  if (days < 0 && days > -7) return weekdayClock(d);
  return shortDate(d);
}

/**
 * Calm zero-spinner cold-open placeholder rendered while an uncached room's full history arrives.
 * Displays soft tonal skeleton bubbles plus the room's known latest message preview when available.
 */
export function ColdOpenPreview({ roomName, last, lastAt, lastMine = false, authorName }: ColdOpenPreviewProps) {
  const { colors, radius, spacing, warm } = useTheme();
  const warmLook = useWarmChat();
  const trimmedLast = last?.trim() ?? "";
  const hasPreview = trimmedLast.length > 0;
  const previewTime = formatPreviewTime(lastAt);
  const bubbleRadius = radius.bubble;
  const tailRadius = 8;

  const theirsBg = colors.surfaceL2;
  const mineBg = colors.surfaceL3;
  const barStrong = colors.surfaceL3;
  const barSoft = colors.borderLight;

  const previewBg = lastMine ? (warmLook ? warm.userBubble : colors.bubbleMine) : colors.bubbleTheirs;
  const previewTextColor = lastMine ? (warmLook ? colors.text : colors.onBubbleMine) : colors.text;
  const previewEdge = lastMine ? "transparent" : colors.bubbleTheirsEdge;

  return (
    <View
      testID="chat-cold-open-preview"
      style={[styles.root, { gap: spacing.md, paddingVertical: spacing.md }]}
      accessibilityLabel={roomName ? `Loading messages in ${roomName}` : "Loading messages"}
    >
      <View
        testID="chat-cold-open-skeleton"
        style={[styles.skeletonGroup, { gap: spacing.md }]}
        importantForAccessibility="no-hide-descendants"
      >
        <View style={styles.theirsAlign}>
          <View
            style={[
              styles.skeletonBubble,
              styles.skeletonTheirsWide,
              {
                backgroundColor: theirsBg,
                borderColor: barSoft,
                borderRadius: bubbleRadius,
                borderBottomLeftRadius: tailRadius,
                gap: spacing.xs + 2,
              },
            ]}
          >
            <View style={[styles.bar, styles.barFull, { backgroundColor: barStrong }]} />
            <View style={[styles.bar, styles.barMedium, { backgroundColor: barSoft }]} />
          </View>
        </View>
        <View style={styles.mineAlign}>
          <View
            style={[
              styles.skeletonBubble,
              styles.skeletonMine,
              {
                backgroundColor: mineBg,
                borderColor: "transparent",
                borderRadius: bubbleRadius,
                borderBottomRightRadius: tailRadius,
              },
            ]}
          >
            <View style={[styles.bar, styles.barShort, { backgroundColor: barSoft }]} />
          </View>
        </View>
        <View style={styles.theirsAlign}>
          <View
            style={[
              styles.skeletonBubble,
              styles.skeletonTheirsNarrow,
              {
                backgroundColor: theirsBg,
                borderColor: barSoft,
                borderRadius: bubbleRadius,
                borderBottomLeftRadius: tailRadius,
                gap: spacing.xs + 2,
              },
            ]}
          >
            <View style={[styles.bar, styles.barLong, { backgroundColor: barStrong }]} />
            <View style={[styles.bar, styles.barHalf, { backgroundColor: barSoft }]} />
          </View>
        </View>
      </View>

      {hasPreview ? (
        <View testID="chat-cold-open-last-preview" style={[styles.previewRow, lastMine ? styles.mineAlign : styles.theirsAlign]}>
          <View style={[styles.previewStack, lastMine ? styles.mineItems : styles.theirsItems, { gap: spacing.xs }]}>
            {!lastMine && authorName ? (
              <Text variant="caption" tone="tertiary" numberOfLines={1}>
                {authorName}
              </Text>
            ) : null}
            <View
              style={[
                styles.previewBubble,
                {
                  backgroundColor: previewBg,
                  borderColor: previewEdge,
                  borderWidth: lastMine ? 0 : StyleSheet.hairlineWidth,
                  borderRadius: bubbleRadius,
                  borderBottomLeftRadius: lastMine ? bubbleRadius : tailRadius,
                  borderBottomRightRadius: lastMine ? tailRadius : bubbleRadius,
                },
              ]}
            >
              <Text variant="chat" numberOfLines={4} style={{ color: previewTextColor }}>
                {trimmedLast}
              </Text>
            </View>
            {previewTime ? (
              <Text variant="caption" tone="tertiary">
                {previewTime}
              </Text>
            ) : null}
          </View>
        </View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  root: { flex: 1, justifyContent: "flex-end" },
  skeletonGroup: { width: "100%" },
  theirsAlign: { alignItems: "flex-start" },
  mineAlign: { alignItems: "flex-end" },
  theirsItems: { alignItems: "flex-start" },
  mineItems: { alignItems: "flex-end" },
  skeletonBubble: {
    paddingHorizontal: 16,
    paddingVertical: 14,
    borderWidth: StyleSheet.hairlineWidth,
  },
  skeletonTheirsWide: { width: "74%" },
  skeletonTheirsNarrow: { width: "62%" },
  skeletonMine: { width: "48%" },
  bar: { height: 10, borderRadius: 5 },
  barFull: { width: "92%" },
  barLong: { width: "84%" },
  barMedium: { width: "66%" },
  barHalf: { width: "52%" },
  barShort: { width: "76%" },
  previewRow: { width: "100%" },
  previewStack: { maxWidth: "82%" },
  previewBubble: { paddingHorizontal: 16, paddingVertical: 11 },
});
