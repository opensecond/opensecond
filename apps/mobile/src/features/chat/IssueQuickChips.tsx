import { Pressable, ScrollView, StyleSheet } from "react-native";
import { useTheme } from "@/theme";
import { GlassPill, Text } from "@/ui";

export interface IssueQuickChipsProps {
  chips: readonly string[];
  onPick: (chip: string) => void;
}

/** Horizontal quick-ask chip strip rendered above the composer inside `# issues`. */
export function IssueQuickChips({ chips, onPick }: IssueQuickChipsProps) {
  const { colors } = useTheme();
  if (chips.length === 0) return null;
  return (
    <ScrollView
      horizontal
      testID="issues-quick-chips"
      showsHorizontalScrollIndicator={false}
      keyboardShouldPersistTaps="handled"
      contentContainerStyle={styles.row}
    >
      {chips.map((chip) => (
        <GlassPill key={chip} interactive style={styles.pill}>
          <Pressable
            onPress={() => onPick(chip)}
            accessibilityRole="button"
            accessibilityLabel={chip}
            style={({ pressed }) => [styles.inner, pressed && styles.pressed]}
          >
            <Text numberOfLines={1} style={[styles.text, { color: colors.text }]}>
              {chip}
            </Text>
          </Pressable>
        </GlassPill>
      ))}
    </ScrollView>
  );
}

const styles = StyleSheet.create({
  row: { paddingHorizontal: 16, paddingBottom: 10, gap: 8 },
  pill: { height: 38, borderRadius: 999 },
  inner: { height: 38, justifyContent: "center", paddingHorizontal: 15 },
  pressed: { opacity: 0.7 },
  text: { fontSize: 14, lineHeight: 18, fontWeight: "600" },
});
