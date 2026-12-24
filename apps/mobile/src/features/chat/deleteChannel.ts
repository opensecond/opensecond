import { Alert } from "react-native";

/** Native confirmation prompt before permanently deleting a channel and its messages. */
export function confirmDeleteChannel(channelName: string, onConfirm: () => void): void {
  Alert.alert(
    `Delete #${channelName}?`,
    "This permanently deletes the channel and all of its messages. Threads created here will be kept, and this cannot be undone.",
    [
      { text: "Cancel", style: "cancel" },
      { text: "Delete", style: "destructive", onPress: onConfirm },
    ],
  );
}
