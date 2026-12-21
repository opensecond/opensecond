import { Pressable, StyleSheet, View } from "react-native";
import { minTap, useTheme } from "@/theme";
import { Text } from "./Text";

export interface SuggestionChipsProps {
  suggestions: readonly string[];
  onPick: (suggestion: string) => void;
  testID?: string;
}

/**
 * Things to say in an empty chat, one chip under another. Each is as wide as its words up to the column, and one whose
 * words wrap grows around them with the same air above and below as a one-line chip, never into its neighbours.
 */
export function SuggestionChips({ suggestions, onPick, testID }: SuggestionChipsProps) {
  const { colors } = useTheme();
  return (
    <View testID={testID} style={styles.column}>
      {suggestions.map((suggestion) => (
        <Pressable
          key={suggestion}
          onPress={() => onPick(suggestion)}
          accessibilityRole="button"
          accessibilityLabel={suggestion}
          style={({ pressed }) => [
            styles.chip,
            { backgroundColor: pressed ? colors.surfaceL4 : colors.controlFill, borderColor: colors.borderDefault },
          ]}
        >
          <Text variant="callout" weight="600" align="center" style={styles.words}>
            {suggestion}
          </Text>
        </Pressable>
      ))}
    </View>
  );
}

const styles = StyleSheet.create({
  column: { alignItems: "center", gap: 10 },
  // Round ends at one line (half of minTap); fixed, so a taller chip keeps corners that clear its words.
  chip: {
    minHeight: minTap,
    maxWidth: "100%",
    justifyContent: "center",
    paddingHorizontal: 20,
    paddingVertical: 12,
    borderRadius: minTap / 2,
    borderWidth: StyleSheet.hairlineWidth,
  },
  words: { flexShrink: 1 },
});
