import { useEffect, useRef } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import Animated, { useAnimatedStyle, useReducedMotion, useSharedValue, withSequence, withTiming } from "react-native-reanimated";
import { GroupAvatar, groupAvatarAccessibilityLabel, type GroupAvatarFace } from "@/ui";
import { ringArcSegments, ringStatusText, type GroupRingSummary, type RingIssueState } from "./rings";

export interface GroupRingProps {
  room: number;
  name: string;
  faces: readonly Pick<GroupAvatarFace, "id" | "name" | "role">[];
  memberNames?: readonly string[];
  spaceTag?: string | null;
  ring: GroupRingSummary | null | undefined;
  onPress: () => void;
}

const FACE_BOX = 50;
const RING_BOX = 58;
const RING_RADIUS = 27;

/**
 * Group channel avatar wearing the same segmented issue ring and outer dimensions as `FaceRing`.
 * Tapping the ring opens that group's issue story; tapping the row body opens chat.
 */
export function GroupRing({ room, name, faces, memberNames, spaceTag, ring, onPress }: GroupRingProps) {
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

  const states: RingIssueState[] = (ring?.issues ?? []).map((i) => i.state).filter((s): s is RingIssueState => s !== "done");
  const segments = ringArcSegments(states, RING_RADIUS);
  const hasOpen = (ring?.issues.length ?? 0) > 0;
  const statusText = ring
    ? ringStatusText({
        needs: ring.needsCount,
        moving: ring.movingCount,
        paused: ring.pausedCount,
        waiting: ring.waitingCount,
      })
    : "no open issues";
  const label = groupAvatarAccessibilityLabel(name, memberNames ?? faces.map((f) => f.name), statusText, spaceTag);

  return (
    <Pressable
      testID={`home-row-ring-${room}`}
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={label}
      accessibilityHint={hasOpen ? "Opens issue story" : "Opens chat"}
      style={({ pressed }) => [styles.touch, pressed && styles.pressed]}
    >
      <Animated.View style={[styles.wrap, animatedStyle]}>
        <View pointerEvents="none" style={styles.ringWrap}>
          <GroupAvatar testID={`group-avatar-${room}`} faces={faces} size={RING_BOX} showRing segments={segments} />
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
  ringWrap: {
    position: "absolute",
    left: -4,
    top: -4,
  },
});
