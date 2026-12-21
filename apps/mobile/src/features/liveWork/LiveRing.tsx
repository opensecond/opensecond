import { Pressable, StyleSheet, View } from "react-native";
import { CircularProgressRing, type RingState } from "@/features/tasks/CircularProgressRing";
import { useTheme } from "@/theme";
import { Text } from "@/ui";
import { liveWorkLabel, type LiveWorkItem } from "./liveWork";

/** The widest a live ring gets beside the room menu, its count too: no more than one of the bar's circles. */
export const LIVE_RING_MAX = 44;

export interface LiveRingProps {
  done: number;
  total: number;
  state: RingState;
  /** How many it stands for: shown from two on, "9+" past nine. */
  count: number;
  label: string;
  onPress: () => void;
  testID?: string;
}

/**
 * Live work in the room's top bar: a small progress ring and, for more than one, their number. Never any words: the
 * room's name has the middle of the bar, and the words are a tap away.
 */
export function LiveRing({ done, total, state, count, label, onPress, testID }: LiveRingProps) {
  const { colors } = useTheme();
  const many = count > 1;
  return (
    <Pressable
      testID={testID}
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={label}
      hitSlop={8}
      style={({ pressed }) => [
        styles.ring,
        { borderColor: colors.borderDefault, backgroundColor: colors.surfaceL1, opacity: pressed ? 0.72 : 1 },
      ]}
    >
      <CircularProgressRing done={done} total={total} state={state} size={many ? 14 : 16} />
      {many ? (
        <View>
          <Text variant="caption" weight="600" tone="secondary" numberOfLines={1} maxFontSizeMultiplier={1} style={styles.count}>
            {count > 9 ? "9+" : count}
          </Text>
        </View>
      ) : null}
    </Pressable>
  );
}

/** Work running where this room's own bars don't show it (`uncoveredWork`): a ring that lists it all. Nothing without any. */
export function LiveWorkRing({ items, onPress }: { items: readonly LiveWorkItem[]; onPress: () => void }) {
  const label = liveWorkLabel(items);
  if (!label) return null;
  return (
    <LiveRing
      testID="live-work-ring"
      done={items[0]?.planDone ?? 0}
      total={items[0]?.planTotal ?? 0}
      state="running"
      count={items.length}
      label={`${label}. Shows what is running`}
      onPress={onPress}
    />
  );
}

const styles = StyleSheet.create({
  ring: {
    height: 28,
    minWidth: 28,
    maxWidth: LIVE_RING_MAX,
    borderRadius: 14,
    borderWidth: 1,
    paddingHorizontal: 5,
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "center",
    gap: 3,
  },
  count: { fontVariant: ["tabular-nums"] },
});
