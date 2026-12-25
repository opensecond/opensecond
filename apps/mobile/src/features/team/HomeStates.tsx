import { ScrollView, StyleSheet, View } from "react-native";
import { useTheme } from "@/theme";
import { Button, EmptyState, Loading } from "@/ui";
import type { HomeStage } from "./model";

export interface HomeStandInProps {
  stage: Exclude<HomeStage, "ready">;
  /** Your computer's name, asleep or out of reach. */
  homeName: string;
  /** Room for what floats over the page's top and foot. */
  top: number;
  bottom: number;
  onRetry: () => void;
  onLite: () => void;
  onLinkComputer: () => void;
  onDevices: () => void;
}

/**
 * What Home shows in place of your team until there is one to show: a spinner while OpenSecond is being reached; with no
 * computer linked, what to do about it; and with yours out of reach, that it is asleep. Each way out is a button here as
 * well as in the chrome floating over it (HomeScreen), so Home is never a dead end.
 */
export function HomeStandIn({ stage, homeName, top, bottom, onRetry, onLite, onLinkComputer, onDevices }: HomeStandInProps) {
  const { spacing } = useTheme();
  return (
    <ScrollView
      testID={`home-${stage}`}
      contentContainerStyle={[styles.page, { paddingTop: top, paddingBottom: bottom }]}
      scrollIndicatorInsets={{ top, bottom }}
    >
      {stage === "loading" ? (
        <Loading label="Reaching OpenSecond" />
      ) : stage === "noInternet" ? (
        <EmptyState
          icon="cloud-offline-outline"
          title="No internet connection"
          message="Your phone appears to be offline. Your team appears here automatically once internet returns."
          action={
            <View style={[styles.actions, { gap: spacing.sm }]}>
              <Button label="Try again" icon="refresh-outline" onPress={onRetry} block />
            </View>
          }
        />
      ) : stage === "slowConnecting" ? (
        <EmptyState
          icon="refresh-outline"
          title="Slow connection"
          message={`Still reaching ${homeName}… Your team appears as soon as the connection clears.`}
          action={
            <View style={[styles.actions, { gap: spacing.sm }]}>
              <Button label="Try again" icon="refresh-outline" onPress={onRetry} block />
            </View>
          }
        />
      ) : stage === "noServer" ? (
        <EmptyState
          icon="people-outline"
          title="Your team gathers here"
          message="Chat with Ember Lite on this phone now. Link a computer when you're ready, and your assistant and teammates show here."
          action={
            <View style={[styles.actions, { gap: spacing.sm }]}>
              <Button label="Open Ember Lite" icon="sparkles-outline" onPress={onLite} block />
              <Button label="Link a computer" icon="qr-code-outline" variant="secondary" onPress={onLinkComputer} block />
            </View>
          }
        />
      ) : (
        <EmptyState
          icon="moon-outline"
          title={`${homeName} is asleep`}
          message={`Your team shows here once ${homeName} answers. Ember Lite still works on this phone.`}
          action={
            <View style={[styles.actions, { gap: spacing.sm }]}>
              <Button label="Try again" icon="refresh-outline" onPress={onRetry} block />
              <Button label="Open Ember Lite" icon="sparkles-outline" variant="secondary" onPress={onLite} block />
              <Button label="Devices" variant="plain" onPress={onDevices} block />
            </View>
          }
        />
      )}
    </ScrollView>
  );
}

const styles = StyleSheet.create({
  page: { flexGrow: 1 },
  actions: { alignSelf: "center", width: "100%", maxWidth: 340, marginTop: 8 },
});
