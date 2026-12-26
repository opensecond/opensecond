import { useState } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import { chatCardSurface } from "./chatCard";
import { eventLines, eventSummary, isIgnoredEventOnly, noticedLine } from "./rows";

/**
 * What the server told the ember (events, check-ins): not conversation, so one quiet whisper in the middle, `Juniper
 * noticed · …` (`noticer`: the ember's name, or the room's agent) in small muted words; a tap lists them in a card.
 */
export function EventBatch({ text, noticer }: { text: string; noticer: string }) {
  const theme = useTheme();
  const { colors, spacing } = theme;
  const [openForText, setOpenForText] = useState<string | null>(null);
  if (isIgnoredEventOnly(text)) return null;
  const open = openForText === text;
  const lines = eventLines(text);
  const summary = lines.length > 0 ? eventSummary(lines) : text;
  return (
    <View style={[styles.center, { gap: spacing.sm }]}>
      <Pressable
        onPress={() => setOpenForText((cur) => (cur === text ? null : text))}
        disabled={lines.length === 0}
        accessibilityRole="button"
        accessibilityLabel={`${noticer} noticed: ${summary}`}
        accessibilityHint={open ? "Hides the list" : `Shows what ${noticer} noticed`}
        hitSlop={8}
        style={[styles.row, styles.whisper, { gap: 4 }]}
      >
        <Text numberOfLines={1} style={[styles.words, { color: colors.textSecondary }]}>
          {noticedLine(noticer, summary)}
        </Text>
        {lines.length > 0 && <Icon name={open ? "chevron-down" : "chevron-forward"} size={14} color={colors.textTertiary} />}
      </Pressable>
      {open && (
        <View style={[styles.list, chatCardSurface(theme, 20), { gap: spacing.sm, padding: spacing.md }]}>
          {lines.map((line, i) => (
            <View key={i} style={[styles.row, { gap: spacing.sm }]}>
              <Icon
                name={line.kind === "checkin" ? "alarm-outline" : "ellipse"}
                size={line.kind === "checkin" ? 14 : 6}
                color={colors.textTertiary}
              />
              <Text variant="footnote" tone="secondary" numberOfLines={2} style={styles.shrink}>
                {line.text}
              </Text>
            </View>
          ))}
        </View>
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  center: { alignItems: "center" },
  row: { flexDirection: "row", alignItems: "center" },
  whisper: { minHeight: 30, maxWidth: "92%" },
  words: { flexShrink: 1, fontSize: 13.5, lineHeight: 18, fontWeight: "500" },
  list: { alignSelf: "stretch", maxWidth: 440 },
  shrink: { flexShrink: 1 },
});
