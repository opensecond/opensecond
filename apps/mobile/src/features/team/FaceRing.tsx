import { useEffect, useRef } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import Animated, { useAnimatedStyle, useReducedMotion, useSharedValue, withSequence, withTiming } from "react-native-reanimated";
import Svg, { Circle } from "react-native-svg";
import { useTheme, type CastRole } from "@/theme";
import { TeammateAvatar } from "@/ui";
import { ringArcSegments, type RingIssueState, type TeammateRingSummary } from "./rings";

export interface FaceRingProps {
  role: CastRole;
  name: string;
  room: number;
  ring: TeammateRingSummary | null | undefined;
  lead?: boolean;
  asleep?: boolean;
  onPress: () => void;
}

const FACE_BOX = 50;
const RING_BOX = 58;
const RING_RADIUS = 27;

/**
 * Teammate avatar wearing their segmented issue status ring on the Home list (view: "Rings on
 * faces"). Tapping the ring opens that teammate's issue story; tapping the row body opens chat.
 */
export function FaceRing({ role, name, room, ring, lead = false, asleep = false, onPress }: FaceRingProps) {
  const { warm } = useTheme();
  const reduced = useReducedMotion() === true;
  const scale = useSharedValue(1);
  const prevSignature = useRef(ring?.signature ?? "");

  useEffect(() => {
    const sig = ring?.signature ?? "";
    if (sig !== prevSignature.current) {
      prevSignature.current = sig;
      if (!reduced && sig !== "") {
        scale.value = withSequence(withTiming(1.12, { duration: 240 }), withTiming(1, { duration: 460 }));
      } else {
        scale.value = 1;
      }
    }
  }, [ring?.signature, reduced, scale]);

  const animatedStyle = useAnimatedStyle(() => ({
    transform: [{ scale: scale.value }],
  }));

  const stateColors: Record<RingIssueState, string> = {
    needs: warm.ringNeeds ?? warm.sun,
    moving: warm.ringMoving ?? warm.okDot,
    paused: warm.ringUpNext ?? "rgba(128,128,128,0.3)",
    waiting: warm.ringUpNext ?? "rgba(128,128,128,0.3)",
  };
  const trackColor = warm.ringTrack ?? "rgba(128,128,128,0.18)";
  const states: RingIssueState[] = (ring?.issues ?? []).map((i) => i.state).filter((s): s is RingIssueState => s !== "done");
  const segments = ringArcSegments(states, RING_RADIUS);
  const hasOpen = (ring?.issues.length ?? 0) > 0;
  const center = RING_BOX / 2;

  return (
    <Pressable
      testID={`home-row-ring-${room}`}
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={ring?.spokenLabel ?? `${name}, no open issues`}
      accessibilityHint={hasOpen ? "Opens issue story" : "Opens chat"}
      style={({ pressed }) => [styles.touch, pressed && styles.pressed]}
    >
      <Animated.View style={[styles.wrap, animatedStyle]}>
        <Svg width={RING_BOX} height={RING_BOX} viewBox={`0 0 ${RING_BOX} ${RING_BOX}`} pointerEvents="none" style={styles.svg}>
          {segments.length === 0 ? (
            <Circle cx={center} cy={center} r={RING_RADIUS} stroke={trackColor} strokeWidth={3} fill="none" />
          ) : (
            segments.map((seg, idx) => (
              <Circle
                key={`${seg.state}-${idx}`}
                cx={center}
                cy={center}
                r={RING_RADIUS}
                stroke={stateColors[seg.state]}
                strokeWidth={3}
                strokeLinecap="round"
                fill="none"
                strokeDasharray={seg.dashArray}
                strokeDashoffset={seg.dashOffset}
                transform={`rotate(-90 ${center} ${center})`}
              />
            ))
          )}
        </Svg>
        <View pointerEvents="none" style={styles.face}>
          <TeammateAvatar role={role} name={name} state={asleep ? "sleep" : "idle"} size={42} lead={lead} />
        </View>
      </Animated.View>
    </Pressable>
  );
}

const styles = StyleSheet.create({
  touch: {
    width: FACE_BOX,
    height: FACE_BOX,
    alignItems: "center",
    justifyContent: "center",
  },
  pressed: { opacity: 0.85 },
  wrap: {
    width: FACE_BOX,
    height: FACE_BOX,
    alignItems: "center",
    justifyContent: "center",
  },
  svg: {
    position: "absolute",
    left: -4,
    top: -4,
  },
  face: {
    width: 42,
    height: 42,
    alignItems: "center",
    justifyContent: "center",
  },
});
