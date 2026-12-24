import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Alert, Pressable, ScrollView, StyleSheet, View } from "react-native";
import { ASSISTANT, type Issue, type RoomRow } from "@/api";
import { mainRoom } from "@/config";
import { inBackground } from "@/log";
import { api } from "@/services";
import { queryKeys } from "@/state/query";
import { minTap, useTheme } from "@/theme";
import { Icon, Sheet, Text, TextField } from "@/ui";
import { defaultHandoffRoom, handoffMessage, handoffRooms } from "./personal";

export interface HandOffSheetProps {
  /** The task being handed off; none: the sheet is closed. */
  task: Issue | null;
  rooms: readonly RoomRow[] | null | undefined;
  /** What your ember is called. */
  ember: string;
  onClose: () => void;
  /** Handed off: open the room it went to. */
  onHandedOff: (room: number) => void;
}

/**
 * Hand off to your ember: a one-way bridge from your own list into a room. You pick the room (the task's project room, else
 * Main) and may add a note; the note goes into that room as your message, and the task becomes your ember's.
 */
export function HandOffSheet({ task, rooms, ember, onClose, onHandedOff }: HandOffSheetProps) {
  const { colors, spacing } = useTheme();
  const client = useQueryClient();
  const choices = handoffRooms(rooms, mainRoom);
  const [room, setRoom] = useState<number>(mainRoom);
  const [note, setNote] = useState("");
  const [sending, setSending] = useState(false);
  // Only a newly picked task resets the choice; a state refresh doesn't.
  const [forTask, setForTask] = useState<number | null>(null);
  if (task && task.id !== forTask) {
    setForTask(task.id);
    setRoom(defaultHandoffRoom(task, rooms, mainRoom));
    setNote("");
  }
  const roomName = choices.find((r) => r.id === room)?.name ?? "Main";
  const send = () => {
    if (!task || sending) return;
    setSending(true);
    inBackground(
      (async () => {
        try {
          // Ownership first: if it fails, nothing was said in the room.
          await api.settings.apply({ taskSet: { id: task.id, owner: ASSISTANT } });
          await api.chat.talk({ text: handoffMessage(task, note, ember), files: [], room });
          await client.invalidateQueries({ queryKey: queryKeys.allStates });
          onClose();
          onHandedOff(room);
          Alert.alert(`Handed off to ${ember}`, `“${task.title}” is in ${roomName} now.`);
        } catch (err) {
          Alert.alert("Not handed off", err instanceof Error ? err.message : "Try again in a moment.");
        } finally {
          setSending(false);
        }
      })(),
      "HandOffSheet: send",
    );
  };
  return (
    <Sheet
      visible={task !== null}
      title={`Hand off to ${ember}`}
      onClose={onClose}
      left={{ label: "Cancel", onPress: onClose }}
      right={{ label: sending ? "Sending…" : "Hand off", onPress: send, disabled: sending, strong: true }}
    >
      <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ paddingHorizontal: spacing.lg, gap: spacing.md }}>
        {task ? (
          <Text variant="footnote" tone="secondary" numberOfLines={2}>
            “{task.title}” leaves your list and goes to {ember} in the room you pick.
          </Text>
        ) : null}
        <View accessibilityRole="radiogroup" accessibilityLabel="Channel" style={{ gap: 2 }}>
          {choices.map((r) => {
            const picked = r.id === room;
            return (
              <Pressable
                key={r.id}
                testID={`handoff-room-${r.id}`}
                onPress={() => setRoom(r.id)}
                accessibilityRole="radio"
                accessibilityState={{ selected: picked }}
                accessibilityLabel={r.name}
                style={({ pressed }) => [
                  styles.row,
                  {
                    gap: spacing.md,
                    paddingHorizontal: spacing.sm,
                    backgroundColor: pressed || picked ? colors.selectedBg : "transparent",
                  },
                ]}
              >
                <Icon
                  name={picked ? "radio-button-on" : "radio-button-off"}
                  size={18}
                  color={picked ? colors.focal : colors.textTertiary}
                />
                <Text weight={picked ? "600" : "400"} numberOfLines={1} style={styles.name}>
                  {r.name}
                </Text>
              </Pressable>
            );
          })}
        </View>
        <TextField
          value={note}
          onChangeText={setNote}
          placeholder="Add a note (optional)"
          accessibilityLabel="Note for the hand-off"
          multiline
        />
      </ScrollView>
    </Sheet>
  );
}

const styles = StyleSheet.create({
  row: { minHeight: minTap, flexDirection: "row", alignItems: "center", borderRadius: 10 },
  name: { flex: 1 },
});
