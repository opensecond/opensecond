import * as Haptics from "expo-haptics";
import { Pressable, StyleSheet, View } from "react-native";
import Svg, { Circle, Defs, G, LinearGradient, Path, RadialGradient, Rect, Stop } from "react-native-svg";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { CRESCENT, Icon, TeammateAvatar, Text } from "@/ui";
import { facePlacement } from "@/ui/coreCast";
import { DAY_LIGHTS, sceneInk } from "./model";

/** The scene's own box, in points at its drawn width (the card's width scales it). */
const W = 356;
const H = 140;

const STARS: readonly [number, number, number][] = [
  [30, 22, 1.2],
  [84, 14, 1],
  [118, 34, 1.3],
  [160, 18, 1],
  [206, 30, 1.2],
  [236, 12, 1],
  [340, 20, 1.2],
  [326, 54, 1],
  [60, 46, 1],
];

/** A cloud: three puffs on a rounded base. */
function Cloud({ x, y, scale, fill }: { x: number; y: number; scale: number; fill: string }) {
  return (
    <G transform={`translate(${x} ${y}) scale(${scale})`} fill={fill}>
      <Circle r={9} />
      <Circle cx={13} cy={-6} r={12} />
      <Circle cx={28} r={9} />
      <Rect x={-7} y={-2} width={43} height={11} rx={5.5} />
    </G>
  );
}

/** How big the two faces are drawn, in the scene's units. */
const LEAD_SIZE = 80;
const CODER_SIZE = 54;

/**
 * The Morning/Evening scene: a sky (blue with the sun in the Morning, dusk violet with stars and the moon in the
 * Evening), rolling hills, a tree and a small house (its window lit at night), and two of the cast peeking over the
 * front hill. Faces come from TeammateAvatar alone; the front hill is drawn over them.
 */
export function DayScene({ width, evening }: { width: number; evening: boolean }) {
  const ink = sceneInk(evening);
  const k = width / W;
  const height = H * k;
  // Each is placed by its disc's centre in the scene.
  const lead = facePlacement("lead", LEAD_SIZE * k, 86 * k, 108 * k);
  const coder = facePlacement("coder", CODER_SIZE * k, 152 * k, 113 * k);
  return (
    <View
      testID={evening ? "profile-scene-evening" : "profile-scene-morning"}
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={{ width, height }}
    >
      <Svg width={width} height={height} viewBox={`0 0 ${W} ${H}`}>
        <Defs>
          <LinearGradient id="day-sky" x1="0" y1="0" x2="0" y2="1">
            <Stop offset="0" stopColor={ink.sky[0]} />
            <Stop offset="0.5" stopColor={ink.sky[1]} />
            <Stop offset="0.85" stopColor={ink.sky[2]} />
          </LinearGradient>
          <RadialGradient id="day-lamp">
            <Stop offset="0" stopColor="#FFD27A" stopOpacity={0.7} />
            <Stop offset="1" stopColor="#FFD27A" stopOpacity={0} />
          </RadialGradient>
        </Defs>
        <Rect width={W} height={H} fill="url(#day-sky)" />
        {ink.stars ? (
          <G fill="#FFFFFF">
            {STARS.map(([cx, cy, r]) => (
              <Circle key={`${cx}-${cy}`} cx={cx} cy={cy} r={r} />
            ))}
          </G>
        ) : null}
        <G transform="translate(290 42)">
          <Circle r={46} fill={ink.halo} opacity={0.24} />
          <Circle r={32} fill={ink.halo} opacity={0.36} />
          <G transform="scale(0.46) translate(-14)">
            <Circle r={35} fill={ink.orb} />
            <Path d={CRESCENT} fill={ink.crescent} />
          </G>
        </G>
        <Cloud x={42} y={38} scale={1} fill={ink.cloud} />
        <Cloud x={176} y={30} scale={0.7} fill={ink.cloud} />
        <Path d="M0 88Q70 56 150 84T356 70V140H0Z" fill={ink.hills[0]} />
        <Path d="M0 108Q90 84 190 102T356 92V140H0Z" fill={ink.hills[1]} />
        <Circle cx={268} cy={86} r={11} fill={ink.tree} />
        <Path d="M268 88v17" stroke={ink.trunk} strokeWidth={2.5} />
        <G>
          <Rect x={206} y={82} width={38} height={27} fill={ink.wall} />
          <Rect x={237} y={82} width={7} height={27} fill={ink.wallShade} />
          <Path d="M201 84L225 63L249 84" fill={ink.wall} stroke={ink.roof} strokeWidth={6} strokeLinecap="round" strokeLinejoin="round" />
          <Path d="M211 109V97a5 5 0 0 1 10 0v12z" fill={ink.door} />
          {ink.lit ? <Circle cx={232} cy={94} r={22} fill="url(#day-lamp)" /> : null}
          <Rect x={226} y={89} width={10} height={10} rx={1.5} fill={ink.window} />
        </G>
      </Svg>
      <View style={[styles.face, lead]}>
        <TeammateAvatar role="lead" name="Your lead" size={LEAD_SIZE * k} />
      </View>
      <View style={[styles.face, coder]}>
        <TeammateAvatar role="coder" name="Coder" size={CODER_SIZE * k} />
      </View>
      <Svg style={StyleSheet.absoluteFill} width={width} height={height} viewBox={`0 0 ${W} ${H}`} pointerEvents="none">
        <Path d="M0 124Q110 104 220 120T356 112V140H0Z" fill={ink.hills[2]} />
      </Svg>
    </View>
  );
}

/**
 * The Morning/Evening switch under the scene: two halves, the light showing now filled with the sun. A tap on the
 * other keeps that light on this phone; to a screen reader it is a pair of radios.
 */
export function DaySwitch({ evening, onPick }: { evening: boolean; onPick: (light: "morning" | "evening") => void }) {
  const { colors, warm } = useTheme();
  return (
    <View testID="profile-light" accessibilityRole="radiogroup" accessibilityLabel="Appearance" style={styles.switch}>
      {DAY_LIGHTS.map((o) => {
        const on = (o.light === "evening") === evening;
        return (
          <Pressable
            key={o.light}
            testID={`profile-light-${o.light}`}
            onPress={() => {
              if (on) return;
              inBackground(Haptics.selectionAsync(), "Day switch");
              onPick(o.light);
            }}
            accessibilityRole="radio"
            accessibilityState={{ checked: on }}
            accessibilityLabel={o.label}
            style={[styles.half, { backgroundColor: on ? warm.sun : "transparent" }]}
          >
            <Icon
              name={o.light === "morning" ? "sunny-outline" : "moon-outline"}
              size={o.light === "morning" ? 17 : 14}
              weight={on ? "fill" : "regular"}
              color={on ? warm.sunInk : colors.textSecondary}
            />
            <Text style={[styles.halfText, { color: on ? warm.sunInk : colors.textSecondary, fontWeight: on ? "600" : "500" }]}>
              {o.label}
            </Text>
          </Pressable>
        );
      })}
    </View>
  );
}

const styles = StyleSheet.create({
  face: { position: "absolute" },
  switch: { flexDirection: "row", gap: 4, padding: 6 },
  half: { flex: 1, height: 44, borderRadius: 999, flexDirection: "row", alignItems: "center", justifyContent: "center", gap: 8 },
  halfText: { fontSize: 15.5, lineHeight: 20 },
});
