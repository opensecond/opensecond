import { Platform, type StyleProp, type TextStyle } from "react-native";
import { EDITORIAL_SERIF, useTheme } from "@/theme";
import { Text } from "./Text";

/** The editorial serif's style: italic, regular weight, a touch larger than the words around it (1.12em, as the frames set it). */
export function editorialStyle(size: number): TextStyle {
  return {
    fontFamily: Platform.OS === "ios" ? EDITORIAL_SERIF.ios : EDITORIAL_SERIF.android,
    fontStyle: "italic",
    fontWeight: "400",
    fontSize: Math.round(size * 1.12),
    letterSpacing: -0.02 * size,
  };
}

export interface EditorialHeadingProps {
  /** The plain words, set in the heading's own weight. */
  lead: string;
  /** The word or name set in the serif, italic ("Alex.", "your turn.", "live?"). */
  serif: string;
  size?: number;
  /** On its own line under `lead` (a long heading), or after it on the same one. */
  breakBefore?: boolean;
  testID?: string;
  style?: StyleProp<TextStyle>;
}

/** A warm heading: sans in ink with one word or a name in the serif, italic ("Good morning, *Alex.*"). */
export function EditorialHeading({ lead, serif, size = 30, breakBefore = false, testID, style }: EditorialHeadingProps) {
  const { colors } = useTheme();
  return (
    <Text
      testID={testID}
      accessibilityRole="header"
      style={[
        { fontSize: size, lineHeight: Math.round(size * 1.15), fontWeight: "600", letterSpacing: -0.038 * size, color: colors.text },
        style,
      ]}
    >
      {lead}
      {breakBefore ? "\n" : " "}
      <Text style={[editorialStyle(size), { color: colors.text }]}>{serif}</Text>
    </Text>
  );
}
