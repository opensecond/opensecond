import { StyleSheet, View } from "react-native";
import Svg, { Circle } from "react-native-svg";
import { useTheme } from "@/theme";
import { Text } from "./Text";
import { TeammateAvatar } from "./TeammateAvatar";
import { GROUP_FACE_SAFE_DIAMETER, GROUP_RING_BOX, MAX_GROUP_FACES, groupFaceSlots, type GroupAvatarFace } from "./groupAvatarModel";

export type GroupAvatarRingState = "needs" | "moving" | "paused" | "waiting";

export interface GroupAvatarRingSegment {
  readonly state: GroupAvatarRingState;
  readonly dashArray: string;
  readonly dashOffset: number;
}

export interface GroupAvatarProps {
  readonly faces: readonly Pick<GroupAvatarFace, "id" | "name" | "role">[];
  readonly size?: number;
  readonly showRing?: boolean;
  readonly segments?: readonly GroupAvatarRingSegment[];
  readonly testID?: string;
}

const DEFAULT_HEADER_SIZE = 28;
const RING_RADIUS_BASE = 27;
const RING_STROKE_BASE = 3;

/**
 * Shared group avatar rendering up to 4 teammate faces (or `#` when empty) inside the same segmented
 * issue ring used on agent rows. Pass `showRing={false}` for compact unringed placements such as chat headers.
 */
export function GroupAvatar({ faces, size, showRing = true, segments = [], testID }: GroupAvatarProps) {
  const { colors, warm } = useTheme();
  const boxSize = size ?? (showRing ? GROUP_RING_BOX : DEFAULT_HEADER_SIZE);
  const stageSize = showRing ? boxSize : boxSize * (GROUP_RING_BOX / GROUP_FACE_SAFE_DIAMETER);
  const stageOffset = (boxSize - stageSize) / 2;

  const shown = faces.slice(0, MAX_GROUP_FACES);
  const slots = groupFaceSlots(shown.length, stageSize);

  const stateColors: Record<GroupAvatarRingState, string> = {
    needs: warm.ringNeeds ?? warm.sun,
    moving: warm.ringMoving ?? warm.okDot,
    paused: warm.ringUpNext ?? "rgba(128,128,128,0.3)",
    waiting: warm.ringUpNext ?? "rgba(128,128,128,0.3)",
  };
  const trackColor = warm.ringTrack ?? "rgba(128,128,128,0.18)";
  const scale = boxSize / GROUP_RING_BOX;
  const center = boxSize / 2;
  const radius = RING_RADIUS_BASE * scale;
  const strokeWidth = RING_STROKE_BASE * scale;

  return (
    <View testID={testID} pointerEvents="none" style={[styles.box, { width: boxSize, height: boxSize }]}>
      {showRing ? (
        <Svg
          testID={testID ? `${testID}-ring` : "group-avatar-ring"}
          width={boxSize}
          height={boxSize}
          viewBox={`0 0 ${boxSize} ${boxSize}`}
          pointerEvents="none"
          style={styles.ringSvg}
        >
          {segments.length === 0 ? (
            <Circle cx={center} cy={center} r={radius} stroke={trackColor} strokeWidth={strokeWidth} fill="none" />
          ) : (
            segments.map((seg, idx) => (
              <Circle
                key={`${seg.state}-${idx}`}
                cx={center}
                cy={center}
                r={radius}
                stroke={stateColors[seg.state]}
                strokeWidth={strokeWidth}
                strokeLinecap="round"
                fill="none"
                strokeDasharray={seg.dashArray}
                strokeDashoffset={seg.dashOffset}
                transform={`rotate(-90 ${center} ${center})`}
              />
            ))
          )}
        </Svg>
      ) : null}

      {shown.length === 0 ? (
        <Text
          testID={testID ? `${testID}-hash` : "group-avatar-hash"}
          allowFontScaling={false}
          style={[
            styles.hash,
            {
              fontSize: Math.round(stageSize * 0.379),
              lineHeight: Math.round(stageSize * 0.42),
              color: colors.textTertiary,
            },
          ]}
        >
          #
        </Text>
      ) : (
        shown.map((face, idx) => {
          const slot = slots[idx]!;
          return (
            <View
              key={face.id}
              pointerEvents="none"
              style={[
                styles.faceSlot,
                {
                  left: stageOffset + slot.left,
                  top: stageOffset + slot.top,
                  width: slot.size,
                  height: slot.size,
                },
              ]}
            >
              <TeammateAvatar role={face.role} name={face.name} state="idle" size={slot.size} frame="native" lead={false} />
            </View>
          );
        })
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  box: {
    position: "relative",
    alignItems: "center",
    justifyContent: "center",
  },
  ringSvg: {
    position: "absolute",
    left: 0,
    top: 0,
  },
  faceSlot: {
    position: "absolute",
  },
  hash: {
    fontWeight: "600",
    textAlign: "center",
  },
});
