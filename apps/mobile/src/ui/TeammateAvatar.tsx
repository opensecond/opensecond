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
  /** A small ink star at its lower right: your own lead, the one that answers for every Space. */
  lead?: boolean;
  testID?: string;
}

/** What a face is drawn from: its role's colour, the shade its cut-outs take, the ink of its eyes, and whether it sleeps. */
export interface FaceInk {
  fill: string;
  deep: string;
  eye: string;
  asleep: boolean;
}

/**
 * The one place a teammate's character is drawn, in a -50…50 box: the mark's disc in its role's colour, its crescents
 * cut a shade deeper behind it, and two eyes (shut while it sleeps). Everything else about a face (its size, its words,
 * its waiting dot and lead star) lives in TeammateAvatar around it, so another character can take this function's
 * place without anything that shows a teammate changing.
 */
export function CastFace({ role, ink }: { role: CastRole; ink: FaceInk }) {
  return (
    <G transform="translate(0 4)">
      {CAST_PARTS[role].map((transform) => (
        <Path key={transform} d={CRESCENT} fill={ink.deep} transform={transform} />
      ))}
      <Circle r={35} fill={ink.fill} />
      <Path d={CRESCENT} fill={ink.deep} opacity={0.35} transform="rotate(58) translate(-28)" />
      {ink.asleep ? (
        <Path d="M-17 -2Q-11.5 4 -6 -2M6 -2Q11.5 4 17 -2" stroke={ink.eye} strokeWidth={3.2} strokeLinecap="round" fill="none" />
      ) : (
        <G>
          <Circle cx={-11.5} cy={-2} r={5.6} fill={ink.eye} />
          <Circle cx={11.5} cy={-2} r={5.6} fill={ink.eye} />
          <Circle cx={-13.2} cy={-4.6} r={1.9} fill="#FFFFFF" />
          <Circle cx={9.8} cy={-4.6} r={1.9} fill="#FFFFFF" />
        </G>
      )}
    </G>
  );
}

/**
 * A teammate's face (CastFace), with what it is doing around it: while it waits on you a sun dot at its shoulder, while
 * it works a blue one, and your own lead's ink star. Drawn in react-native-svg, so it is crisp at every size and in both
 * lights.
 */
export function TeammateAvatar({ role, name, state = "idle", size = 40, lead = false, testID }: TeammateAvatarProps) {
  const { warm, colors } = useTheme();
  const fill = warm.cast[role];
  // Warm ink reads on every member's colour, in both lights.
  const ink: FaceInk = { fill, deep: mix("#000000", fill, 0.22), eye: warm.sunInk, asleep: state === "sleep" };
  return (
    <View
      testID={testID}
      accessible
      accessibilityRole="image"
      accessibilityLabel={castLabel(name, state)}
      style={{ width: size, height: size, opacity: ink.asleep ? 0.6 : 1 }}
    >
      <Svg width={size} height={size} viewBox="-50 -50 100 100">
        <CastFace role={role} ink={ink} />
        {state === "waiting" ? (
          <Circle testID="teammate-waiting-dot" cx={34} cy={-34} r={11} fill={warm.sun} stroke={colors.background} strokeWidth={4} />
        ) : null}
        {state === "working" ? <Circle cx={34} cy={-34} r={8} fill={warm.work} stroke={colors.background} strokeWidth={4} /> : null}
        {lead ? (
          <G testID="teammate-lead-star" transform="translate(36 38)">
            <Circle r={17} fill={colors.text} stroke={warm.paper} strokeWidth={4} />
            <Path d="M0 -9L2.6 -2.8L9.2 -2.6L4 1.5L5.8 8L0 4.3L-5.8 8L-4 1.5L-9.2 -2.6L-2.6 -2.8Z" fill={warm.sun} />
          </G>
        ) : null}
      </Svg>
    </View>
  );
}

/**
 * A channel's face: three of its teammates huddled (the first larger, in front), as the frames draw a group. Decoration
 * under one label: the channel's name says who it is.
 */
export function TeammateGroupAvatar({
  roles,
  name,
  size = 50,
  testID,
}: {
  roles: readonly CastRole[];
  name: string;
  size?: number;
  testID?: string;
}) {
  const picked = (roles.length > 0 ? roles : (["everyday", "coder", "scout"] as const)).slice(0, 3);
  const small = Math.round(size * 0.5);
  const spots = [
    { left: size * 0.27, top: 0 },
    { left: 0, top: size * 0.42 },
    { left: size * 0.5, top: size * 0.46 },
  ];
  return (
    <View testID={testID} accessible accessibilityRole="image" accessibilityLabel={name} style={{ width: size, height: size }}>
      {picked.map((role, i) => (
        <View key={`${role}-${i}`} style={{ position: "absolute", ...spots[i] }} importantForAccessibility="no-hide-descendants">
          <TeammateAvatar role={role} name={name} size={small} />
        </View>
      ))}
    </View>
  );
}
