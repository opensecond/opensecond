import * as Haptics from "expo-haptics";
import { useState } from "react";
import { PanResponder, StyleSheet, View, type LayoutChangeEvent } from "react-native";
import { inBackground } from "@/log";
import { DIAL_FEEL } from "./modelPickerDial";

export interface QuickToDeepDialProps {
  value: 0 | 1 | 2 | 3 | 4;
  disabled?: boolean;
  isDark: boolean;
  onChange: (next: 0 | 1 | 2 | 3 | 4) => void;
  testID?: string;
}

const SUN = "#FFB84D";
const THUMB = 44;

function clampStop(raw: number): 0 | 1 | 2 | 3 | 4 {
  const rounded = Math.round(raw);
  if (rounded <= 0) return 0;
  if (rounded >= 4) return 4;
  return rounded as 0 | 1 | 2 | 3 | 4;
}

/**
 * Tactile 5-stop Quick-to-Deep pill dial for the agent model picker.
 * Supports dragging, direct stop taps, haptic stop detents, and VoiceOver adjustable actions.
 */
export function QuickToDeepDial({ value, disabled = false, isDark, onChange, testID = "quick-to-deep-dial" }: QuickToDeepDialProps) {
  const [trackWidth, setTrackWidth] = useState(0);

  const commit = (next: 0 | 1 | 2 | 3 | 4) => {
    if (disabled || next === value) return;
    inBackground(Haptics.selectionAsync(), "QuickToDeepDial: step");
    onChange(next);
  };

  const stopFromX = (x: number): 0 | 1 | 2 | 3 | 4 => {
    if (trackWidth <= THUMB) return value;
    const usable = trackWidth - THUMB;
    const ratio = Math.max(0, Math.min(1, (x - THUMB / 2) / usable));
    return clampStop(ratio * 4);
  };

  const panResponder = PanResponder.create({
    onStartShouldSetPanResponder: () => !disabled,
    onMoveShouldSetPanResponder: () => !disabled,
    onPanResponderGrant: (evt) => {
      commit(stopFromX(evt.nativeEvent.locationX));
    },
    onPanResponderMove: (evt) => {
      commit(stopFromX(evt.nativeEvent.locationX));
    },
  });

  const onLayout = (event: LayoutChangeEvent) => {
    const w = event.nativeEvent.layout.width;
    if (w > 0 && Math.abs(w - trackWidth) > 0.5) setTrackWidth(w);
  };

  const usable = Math.max(0, trackWidth - THUMB);
  const thumbLeft = trackWidth > 0 ? (value / 4) * usable : undefined;
  const fillWidth = thumbLeft !== undefined ? thumbLeft + THUMB : `${Math.max(14, (value / 4) * 100)}%`;
  const trackBg = isDark ? "rgba(255, 248, 238, 0.08)" : "rgba(40, 28, 12, 0.07)";
  const dotBg = isDark ? "#8F887E" : "#7A7065";

  return (
    <View
      testID={testID}
      onLayout={onLayout}
      accessibilityRole="adjustable"
      accessibilityLabel="Quick to deep"
      accessibilityValue={{ min: 0, max: 4, now: value, text: DIAL_FEEL[value] }}
      accessibilityActions={[
        { name: "increment", label: "Go deeper" },
        { name: "decrement", label: "Go quicker" },
      ]}
      onAccessibilityAction={(event) => {
        if (disabled) return;
        if (event.nativeEvent.actionName === "increment") commit(clampStop(value + 1));
        if (event.nativeEvent.actionName === "decrement") commit(clampStop(value - 1));
      }}
      style={[styles.track, { backgroundColor: trackBg, opacity: disabled ? 0.6 : 1 }]}
      {...panResponder.panHandlers}
    >
      <View
        pointerEvents="none"
        style={[
          styles.fill,
          {
            backgroundColor: SUN,
            width: typeof fillWidth === "number" ? fillWidth : (fillWidth as `${number}%`),
          },
        ]}
      />

      <View pointerEvents="none" style={styles.dotsRow}>
        {[0, 1, 2, 3, 4].map((idx) => (
          <View key={idx} style={styles.dotSlot}>
            <View style={[styles.dot, { backgroundColor: dotBg, opacity: idx <= value ? 0.55 : 0.85 }]} />
          </View>
        ))}
      </View>

      <View
        pointerEvents="none"
        testID={`${testID}-thumb`}
        style={[
          styles.thumb,
          thumbLeft !== undefined
            ? { left: thumbLeft }
            : {
                left: `${value * 25}%` as `${number}%`,
                marginLeft: value === 0 ? 0 : value === 4 ? -THUMB : -THUMB / 2,
              },
        ]}
      />
    </View>
  );
}

const styles = StyleSheet.create({
  track: {
    height: THUMB,
    width: "100%",
    borderRadius: 999,
    justifyContent: "center",
    position: "relative",
    overflow: "visible",
  },
  fill: {
    position: "absolute",
    left: 0,
    top: 0,
    bottom: 0,
    borderRadius: 999,
  },
  dotsRow: {
    position: "absolute",
    left: 0,
    right: 0,
    top: 0,
    bottom: 0,
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    paddingHorizontal: 19,
  },
  dotSlot: {
    width: 6,
    height: 6,
    alignItems: "center",
    justifyContent: "center",
  },
  dot: {
    width: 5,
    height: 5,
    borderRadius: 2.5,
  },
  thumb: {
    position: "absolute",
    top: 0,
    width: THUMB,
    height: THUMB,
    borderRadius: THUMB / 2,
    backgroundColor: "#FFFFFF",
    shadowColor: "#000000",
    shadowOffset: { width: 0, height: 2 },
    shadowOpacity: 0.32,
    shadowRadius: 6,
    elevation: 4,
    borderWidth: StyleSheet.hairlineWidth,
    borderColor: "rgba(0, 0, 0, 0.08)",
  },
});
