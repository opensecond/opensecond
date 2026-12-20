import { useAudioRecorderState, type AudioRecorder } from "expo-audio";
import { useState } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import { useTheme } from "@/theme";
import { GlassPill, Icon, Text } from "@/ui";
import { chatInk } from "./chatCard";
import { pushLevel, recordingClock, waveBars } from "./voiceWave";

/** The red of a recording in progress: the Listening pill's dot. */
const RECORDING = "#E5484D";

/**
 * The composer while you dictate, as the frames draw it: × to drop the recording, the levels heard as a waveform, how
 * long it has run, and the ink arrow that stops it and writes your words into the box.
 */
export function VoiceBar({ recorder, onCancel, onDone }: { recorder: AudioRecorder; onCancel: () => void; onDone: () => void }) {
  const theme = useTheme();
  const { colors } = theme;
  const ink = chatInk(theme);
  const heard = useAudioRecorderState(recorder, 120);
  // One bar a reading: each new reading of the recorder (its clock moved) adds the level it heard.
  const [wave, setWave] = useState<{ at: number; levels: number[] }>({ at: -1, levels: [] });
  if (heard.isRecording && heard.durationMillis !== wave.at) {
    setWave({ at: heard.durationMillis, levels: pushLevel(wave.levels, heard.metering) });
  }
  const levels = wave.levels;
  return (
    <View testID="composer-voice" style={styles.row}>
      <Pressable
        testID="composer-voice-cancel"
        onPress={onCancel}
        accessibilityRole="button"
        accessibilityLabel="Drop the recording"
        hitSlop={2}
        style={({ pressed }) => [styles.cancel, { backgroundColor: ink.card2, opacity: pressed ? 0.6 : 1 }]}
      >
        <Icon name="close" size={18} color={colors.textSecondary} />
      </Pressable>
      <View style={styles.wave} accessible accessibilityLabel="Listening">
        {waveBars(levels).map((bar, i) => (
          <View
            key={i}
            style={[
              styles.bar,
              { height: bar.height, backgroundColor: bar.heard ? colors.text : colors.textTertiary },
              !bar.heard && styles.faint,
            ]}
          />
        ))}
      </View>
      <Text style={[styles.clock, { color: colors.textSecondary }]}>{recordingClock(heard.durationMillis)}</Text>
      <Pressable
        testID="composer-voice-done"
        onPress={onDone}
        accessibilityRole="button"
        accessibilityLabel="Stop dictation"
        accessibilityHint="Writes your words into the message box"
        hitSlop={2}
        style={({ pressed }) => [styles.done, { backgroundColor: colors.primary, opacity: pressed ? 0.75 : 1 }]}
      >
        <Icon name="arrow-up" size={20} color={colors.onPrimary} weight="bold" />
      </Pressable>
    </View>
  );
}

/** "Listening · speak, then tap the arrow", in a small glass pill above the composer while it records. */
export function ListeningPill() {
  const { colors } = useTheme();
  return (
    <View style={styles.center} pointerEvents="none">
      <GlassPill style={styles.pill}>
        <View style={[styles.rec, { backgroundColor: RECORDING }]} />
        <Text style={[styles.pillWords, { color: colors.textSecondary }]}>
          Listening · <Text style={[styles.pillWords, styles.italic, { color: colors.text }]}>speak, then tap the arrow</Text>
        </Text>
      </GlassPill>
    </View>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center", gap: 10, minHeight: 56, paddingHorizontal: 7 },
  cancel: { width: 40, height: 40, borderRadius: 20, alignItems: "center", justifyContent: "center" },
  wave: { flex: 1, flexDirection: "row", alignItems: "center", gap: 3, height: 30, overflow: "hidden" },
  bar: { width: 3, borderRadius: 2 },
  faint: { opacity: 0.5 },
  clock: { fontSize: 14, lineHeight: 18, fontWeight: "500", fontVariant: ["tabular-nums"] },
  done: { width: 42, height: 42, borderRadius: 21, alignItems: "center", justifyContent: "center" },
  center: { alignItems: "center" },
  pill: { flexDirection: "row", alignItems: "center", gap: 8, height: 32, paddingHorizontal: 13 },
  rec: { width: 8, height: 8, borderRadius: 4 },
  pillWords: { fontSize: 13.5, lineHeight: 18 },
  italic: { fontStyle: "italic" },
});
