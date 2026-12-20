import { View } from "react-native";
import Svg, { Circle, G, Path } from "react-native-svg";
import { useTheme, type CastRole } from "@/theme";
import { mix } from "@/theme/colors";
import { CAST_PARTS, CRESCENT, castLabel, type CastState } from "./cast";

export interface TeammateAvatarProps {
  role: CastRole;
  /** Its name, read out with what it's doing. */
  name: string;
  state?: CastState;
  /** Its width and height, in points. */
  size?: number;
  testID?: string;
}

/**
 * A teammate's face: the mark's disc in its role's colour (cast.ts), its crescents cut a shade deeper behind it, two eyes
 * (shut while it sleeps), and while it waits on you a sun dot at its shoulder. Drawn in react-native-svg, so it is
 * crisp at every size and in both lights.
 */
export function TeammateAvatar({ role, name, state = "idle", size = 40, testID }: TeammateAvatarProps) {
  const { warm, colors } = useTheme();
  const fill = warm.cast[role];
  const deep = mix("#000000", fill, 0.22);
  // Warm ink reads on every member's colour, in both lights.
  const eye = warm.sunInk;
  const asleep = state === "sleep";
  return (
    <View
      testID={testID}
      accessible
      accessibilityRole="image"
      accessibilityLabel={castLabel(name, state)}
      style={{ width: size, height: size, opacity: asleep ? 0.6 : 1 }}
    >
      <Svg width={size} height={size} viewBox="-50 -50 100 100">
        <G transform="translate(0 4)">
          {CAST_PARTS[role].map((transform) => (
            <Path key={transform} d={CRESCENT} fill={deep} transform={transform} />
          ))}
          <Circle r={35} fill={fill} />
          <Path d={CRESCENT} fill={deep} opacity={0.35} transform="rotate(58) translate(-28)" />
          {asleep ? (
            <Path d="M-17 -2Q-11.5 4 -6 -2M6 -2Q11.5 4 17 -2" stroke={eye} strokeWidth={3.2} strokeLinecap="round" fill="none" />
          ) : (
            <G>
              <Circle cx={-11.5} cy={-2} r={5.6} fill={eye} />
              <Circle cx={11.5} cy={-2} r={5.6} fill={eye} />
              <Circle cx={-13.2} cy={-4.6} r={1.9} fill="#FFFFFF" />
              <Circle cx={9.8} cy={-4.6} r={1.9} fill="#FFFFFF" />
            </G>
          )}
        </G>
        {state === "waiting" ? (
          <Circle testID="teammate-waiting-dot" cx={34} cy={-34} r={11} fill={warm.sun} stroke={colors.background} strokeWidth={4} />
        ) : null}
        {state === "working" ? <Circle cx={34} cy={-34} r={8} fill={colors.working} stroke={colors.background} strokeWidth={4} /> : null}
      </Svg>
    </View>
  );
}
