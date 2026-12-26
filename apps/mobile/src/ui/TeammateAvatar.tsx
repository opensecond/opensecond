import { useId } from "react";
import { View } from "react-native";
import Svg, { Circle, Defs, Ellipse, G, LinearGradient, Path, RadialGradient, Stop } from "react-native-svg";
import {
  BOT_BODY_GRADIENT_GEOMETRY,
  BOT_BODY_RADIUS,
  BOT_CAST,
  BOT_FACE_INK,
  BOT_FACE_SPARK,
  BOT_VIEW_BOX,
  botGradients,
  resolveBotIcon,
  type BotHairstyleCode,
} from "@opensecond/bot-icons";
import { useTheme, type CastRole } from "@/theme";
import { FACE_SIDE, castLabel, type CastState } from "./cast";

export interface TeammateAvatarProps {
  role: CastRole;
  /** Optional hairstyle code override (`A1`–`E5`); defaults to the role's signature style. */
  hairstyle?: BotHairstyleCode;
  /** Optional preset ID (legacy or design role name, starter preset, or combined token). */
  preset?: string | null;
  /** Shows the two round hands resting at the bottom edge of the disc. */
  hands?: boolean;
  /** Its name, read out with what it's doing. */
  name: string;
  state?: CastState;
  /** Its width and height, in points. */
  size?: number;
  /** A small ink star at its lower right: your own lead, the one that answers for every Space. */
  lead?: boolean;
  /** `"native"` uses the shared `-52 -61 104 104` viewBox so grouped faces align on one disc baseline. */
  frame?: "centered" | "native";
  testID?: string;
}

/** What a face is drawn from: its role's colour, hair accent colour, the ink of its eyes, and whether it sleeps or smiles. */
export interface FaceInk {
  fill: string;
  deep: string;
  eye: string;
  asleep: boolean;
  happy?: boolean;
}

function sanitizeId(raw: string): string {
  return raw.replace(/[^a-zA-Z0-9_-]/g, "") || "tm";
}

/**
 * The one place a teammate's official character is drawn, whole and centred in a FACE_SIDE square around the origin:
 * shaded circular disc, official hairstyle path behind it, two eyes (shut while it sleeps), and optional round hands.
 */
export function CastFace({
  role,
  ink,
  hairstyle,
  hands = false,
  centered = true,
}: {
  role: CastRole;
  ink: FaceInk;
  hairstyle?: BotHairstyleCode;
  hands?: boolean;
  /** Translates the silhouette's visual midpoint to the origin (disable when using the native `-52 -61 104 104` viewBox). */
  centered?: boolean;
}) {
  const uid = sanitizeId(useId());
  const resolved = resolveBotIcon({ role, hairstyle });
  const gradients = botGradients(ink.fill, ink.deep);
  const [bodyTop, bodyMid, bodyBot] = gradients.body;
  const [hairTop, hairBot] = gradients.hair;
  const [handTop, handBot] = gradients.hands;
  const middle = resolved.hairstyle.center;
  const transform = centered ? `translate(${-middle.x} ${-middle.y})` : undefined;

  return (
    <G transform={transform}>
      <Defs>
        <RadialGradient
          id={`${uid}-body`}
          cx={BOT_BODY_GRADIENT_GEOMETRY.cx}
          cy={BOT_BODY_GRADIENT_GEOMETRY.cy}
          rx={BOT_BODY_GRADIENT_GEOMETRY.r}
          ry={BOT_BODY_GRADIENT_GEOMETRY.r}
          fx={BOT_BODY_GRADIENT_GEOMETRY.cx}
          fy={BOT_BODY_GRADIENT_GEOMETRY.cy}
        >
          <Stop offset="0" stopColor={bodyTop} />
          <Stop offset="0.5" stopColor={bodyMid} />
          <Stop offset="1" stopColor={bodyBot} />
        </RadialGradient>
        <LinearGradient id={`${uid}-hair`} x1="0" y1="0" x2="0" y2="1">
          <Stop offset="0" stopColor={hairTop} />
          <Stop offset="1" stopColor={hairBot} />
        </LinearGradient>
        {hands ? (
          <LinearGradient id={`${uid}-hand`} x1="0" y1="0" x2="0" y2="1">
            <Stop offset="0" stopColor={handTop} />
            <Stop offset="1" stopColor={handBot} />
          </LinearGradient>
        ) : null}
      </Defs>
      <Path d={resolved.hairstyle.path} fill={`url(#${uid}-hair)`} />
      <Circle r={BOT_BODY_RADIUS} fill={`url(#${uid}-body)`} />
      {ink.asleep ? (
        <Path d="M-17 -2Q-11.5 4 -6 -2M6 -2Q11.5 4 17 -2" stroke={ink.eye} strokeWidth={3.2} strokeLinecap="round" fill="none" />
      ) : ink.happy ? (
        <Path
          d="M-17.5 1L-11.5 -6L-5.5 1M5.5 1L11.5 -6L17.5 1"
          stroke={ink.eye}
          strokeWidth={4.2}
          strokeLinecap="round"
          strokeLinejoin="round"
          fill="none"
        />
      ) : (
        <G>
          <Ellipse cx={-11.5} cy={-2} rx={5.2} ry={6.6} fill={ink.eye} />
          <Ellipse cx={-13.2} cy={-4.6} rx={1.86} ry={1.86} fill={BOT_FACE_SPARK} />
          <Ellipse cx={11.5} cy={-2} rx={5.2} ry={6.6} fill={ink.eye} />
          <Ellipse cx={9.8} cy={-4.6} rx={1.86} ry={1.86} fill={BOT_FACE_SPARK} />
        </G>
      )}
      {hands ? (
        <G>
          <Ellipse cx={-19} cy={30} rx={7.1} ry={6.8} fill={BOT_FACE_INK} opacity={0.09} />
          <Ellipse cx={-19} cy={28} rx={6.8} ry={6.8} fill={`url(#${uid}-hand)`} />
          <Ellipse cx={19} cy={30} rx={7.1} ry={6.8} fill={BOT_FACE_INK} opacity={0.09} />
          <Ellipse cx={19} cy={28} rx={6.8} ry={6.8} fill={`url(#${uid}-hand)`} />
        </G>
      ) : null}
    </G>
  );
}

/**
 * A teammate's face (CastFace), with what it is doing around it: while it waits on you a sun dot at its shoulder, while
 * it works a blue one, and your own lead's ink star. Drawn in react-native-svg, so it is crisp at every size and in both
 * lights.
 */
export function TeammateAvatar({
  role,
  hairstyle,
  preset,
  hands = false,
  name,
  state = "idle",
  size = 40,
  lead = false,
  frame = "centered",
  testID,
}: TeammateAvatarProps) {
  const { warm, colors } = useTheme();
  const resolved = resolveBotIcon({ role, hairstyle, preset });
  const member = BOT_CAST[resolved.role];
  const ink: FaceInk = {
    fill: warm.cast[resolved.role] ?? member.disc,
    deep: member.deep,
    eye: BOT_FACE_INK,
    asleep: state === "sleep",
    happy: state === "happy",
  };
  const nativeFrame = frame === "native";
  const viewBox = nativeFrame ? BOT_VIEW_BOX : `${-FACE_SIDE / 2} ${-FACE_SIDE / 2} ${FACE_SIDE} ${FACE_SIDE}`;
  return (
    <View
      testID={testID}
      accessible
      accessibilityRole="image"
      accessibilityLabel={castLabel(name, state)}
      style={{ width: size, height: size, opacity: ink.asleep ? 0.6 : 1 }}
    >
      <Svg width={size} height={size} viewBox={viewBox}>
        <CastFace role={resolved.role} ink={ink} hairstyle={resolved.style} hands={hands} centered={!nativeFrame} />
        {state === "waiting" ? (
          <Circle testID="teammate-waiting-dot" cx={34} cy={-34} r={11} fill={warm.sun} stroke={colors.background} strokeWidth={4} />
        ) : null}
        {state === "working" ? <Circle cx={34} cy={-34} r={8} fill={warm.work} stroke={colors.background} strokeWidth={4} /> : null}
        {lead ? (
          <G testID="teammate-lead-star" transform="translate(35 35)">
            <Circle r={17} fill={colors.text} stroke={warm.paper} strokeWidth={4} />
            <Path d="M0 -9L2.6 -2.8L9.2 -2.6L4 1.5L5.8 8L0 4.3L-5.8 8L-4 1.5L-9.2 -2.6L-2.6 -2.8Z" fill={warm.sun} />
          </G>
        ) : null}
      </Svg>
    </View>
  );
}
