import { Pressable, StyleSheet, View } from "react-native";
import { useTheme } from "@/theme";
import { Icon } from "./Icon";
import { Text } from "./Text";

export const UNDO_WINDOW_MS = 5_000;

export interface MintUndoStripProps {
  label: string;
  remainingSec: number;
  onUndo: () => void;
  testID?: string;
}

/** Warm mint 5s undo strip rendered inline after a 1-tap Tier 1/2 confirmation. */
export function MintUndoStrip({ label, remainingSec, onUndo, testID = "needs-you-undo-strip" }: MintUndoStripProps) {
  const { warm, colors } = useTheme();
  const sec = Math.max(1, Math.ceil(remainingSec));

  return (
    <View
      testID={testID}
      accessibilityLiveRegion="polite"
      style={[
        styles.strip,
        {
          backgroundColor: warm.mintBg,
          borderColor: warm.mintLine,
        },
      ]}
    >
      <Icon name="checkmark-circle" size={16} color={warm.mintInk} />
      <Text numberOfLines={1} style={[styles.label, { color: warm.mintInk }]}>
        {label}
      </Text>
      <Pressable
        testID="needs-you-undo"
        onPress={onUndo}
        hitSlop={8}
        accessibilityRole="button"
        accessibilityLabel={`Undo (${sec}s)`}
        style={({ pressed }) => [
          styles.undoBtn,
          {
            borderColor: warm.mintLine,
            backgroundColor: colors.surface,
            opacity: pressed ? 0.72 : 1,
          },
        ]}
      >
        <Text style={[styles.undoText, { color: warm.mintInk }]}>{`Undo (${sec}s)`}</Text>
      </Pressable>
    </View>
  );
}

const styles = StyleSheet.create({
  strip: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    paddingHorizontal: 12,
    paddingVertical: 10,
    borderRadius: 14,
    borderWidth: 1,
  },
  label: {
    flex: 1,
    minWidth: 0,
    fontSize: 13.5,
    lineHeight: 18,
    fontWeight: "600",
  },
  undoBtn: {
    height: 28,
    borderRadius: 999,
    borderWidth: 1,
    paddingHorizontal: 10,
    alignItems: "center",
    justifyContent: "center",
  },
  undoText: {
    fontSize: 12,
    lineHeight: 16,
    fontWeight: "600",
    fontVariant: ["tabular-nums"],
  },
});
