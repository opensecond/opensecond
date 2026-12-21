import { Linking } from "react-native";
import { inBackground } from "@/log";
import { pushStore } from "@/services";
import { usePush } from "@/state/hooks";
import { Button } from "@/ui";
import { SettingsRow } from "@/ui/SettingsCard";

/** Whether OpenSecond can reach this phone with the app closed, and what to do when it can't: a row of a grouped card. */
export function PushRow() {
  const permission = usePush((s) => s.permission);
  const registered = usePush((s) => s.registered);
  const error = usePush((s) => s.error);
  if (permission === "denied") {
    return (
      <SettingsRow
        icon="notifications-off-outline"
        title="Push notifications are off"
        subtitle="OpenSecond can't reach this phone with the app closed. Turn them on in the phone's settings for this app."
        trailing={
          <Button
            label="Open"
            variant="plain"
            onPress={() => inBackground(Linking.openSettings(), "PushRow: openSettings")}
            accessibilityLabel="Open the phone's settings for this app"
          />
        }
      />
    );
  }
  if (registered)
    return (
      <SettingsRow
        icon="notifications-outline"
        title="Push notifications"
        subtitle="On: OpenSecond reaches this phone with the app closed"
      />
    );
  return (
    <SettingsRow
      icon="notifications-outline"
      title="Push notifications"
      subtitle={error ? `Not set up: ${error}` : "Setting up…"}
      trailing={<Button label="Retry" variant="plain" onPress={() => inBackground(pushStore.getState().sync(), "PushRow: sync")} />}
    />
  );
}
