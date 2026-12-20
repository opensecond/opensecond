import { View } from "react-native";
import { useTheme, type CastRole } from "@/theme";
import { TeammateAvatar } from "./TeammateAvatar";

const names: Readonly<Record<CastRole, string>> = {
  lead: "Your lead",
  coder: "A coder",
  scout: "A scout",
  everyday: "An everyday helper",
  guard: "A guard",
};

/**
 * The whole cast side by side, the lead in the middle and a little larger: the warm welcome on the pairing screens and
 * when a teammate joins. Decoration: the heading under it says what the screen is for.
 */
export function CastLineup({ size = 44, highlight }: { size?: number; highlight?: CastRole }) {
  const { spacing } = useTheme();
  const order: readonly CastRole[] = ["scout", "coder", "lead", "everyday", "guard"];
  return (
    <View
      testID="cast-lineup"
      accessible
      accessibilityRole="image"
      accessibilityLabel="Your team: a lead, a coder, a scout, an everyday helper and a guard"
      style={{ flexDirection: "row", alignItems: "flex-end", justifyContent: "center", gap: spacing.sm }}
    >
      {order.map((role) => (
        <TeammateAvatar
          key={role}
          role={role}
          name={names[role]}
          size={role === (highlight ?? "lead") ? Math.round(size * 1.35) : size}
          state={highlight && role !== highlight ? "sleep" : "idle"}
        />
      ))}
    </View>
  );
}
