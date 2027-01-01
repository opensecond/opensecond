import { useIsFocused, useNavigation } from "@react-navigation/native";
import { useEffect } from "react";
import { Linking, Pressable, View } from "react-native";
import { useAccountAuth } from "@/account/accountStatus";
import { OPENSECOND_DOWNLOAD_URL } from "@/config";
import { accountConfig } from "@/config/account";
import { checkMobileEnvironmentSetup, ENVIRONMENT_SETUP_SIGN_IN_MESSAGE } from "@/features/account/onboardingGate";
import { CloudVmCard } from "@opensecond/ext-cloud-vm/mobile";
import { inBackground } from "@/log";
import { usePluginEnabled } from "@/plugins";
import { useCloudVmMobileUiKit } from "@/plugins/mobileHostUiKit";
import { prefsStore } from "@/services";
import { useSession } from "@/state/hooks";
import { useCloudVms, useOpenSecondState, useMachines, useSleepCloudVm, useWakeCloudVm } from "@/state/queries";
import { useTheme } from "@/theme";
import { Button, Card, EmptyState, ErrorState, Icon, Loading, Screen, Text, usePullRefresh } from "@/ui";
import { accountsOn, countLine, isHomeDevice, resolveHomeDeviceName, updatedLine } from "./huts";
import { MachineCard } from "./MachineCard";
import { isOlderServer, olderServerText } from "./machines";

/**
 * Devices: each computer Ember works on, marking the primary computer as Home (asked every 10 s while the page is in
 * front), with the accounts kept on each from the state. Add a device opens the pairing code in Settings › Devices.
 */
export function MachinesScreen() {
  const focused = useIsFocused();
  const serverUrl = useSession((s) => s.serverUrl);
  const homeMachineId = useSession((s) => s.machineId);
  const hasServer = serverUrl !== null;
  const cloudVmEnabled = usePluginEnabled("cloud-vm");
  const page = useMachines(focused && hasServer);
  const cloudVms = useCloudVms(focused && hasServer && cloudVmEnabled);
  const wakeVm = useWakeCloudVm();
  const sleepVm = useSleepCloudVm();
  const state = useOpenSecondState();
  const navigation = useNavigation();
  const accountAuth = useAccountAuth();
  const cloudVmUi = useCloudVmMobileUiKit();
  const { colors, radius, spacing } = useTheme();
  const pull = usePullRefresh(page.refetch);
  const addDevice = () =>
    hasServer ? navigation.navigate("SettingsGroup", { group: "devices" }) : navigation.navigate("AddServer", { role: "server" });
  const openDownload = () => inBackground(Linking.openURL(OPENSECOND_DOWNLOAD_URL), "MachinesScreen: download");
  const openEnvironmentSetup = () => {
    const decision = checkMobileEnvironmentSetup({
      accountEnabled: accountConfig !== null,
      accountSignedIn: accountAuth.isSignedIn,
    });
    if (decision.allowed) navigation.navigate(decision.screen);
    else if (decision.reason === "signInRequired") navigation.navigate(decision.screen, decision.params);
  };

  const listedMachines = page.data?.machines;
  useEffect(() => {
    if (!listedMachines || listedMachines.length === 0) return;
    const homeName = resolveHomeDeviceName(listedMachines, {
      homeMachineId,
      serverHost: serverUrl,
      cachedName: prefsStore.getState().homeDeviceName,
    });
    if (homeName && prefsStore.getState().homeDeviceName !== homeName) {
      prefsStore.getState().setHomeDeviceName(homeName);
    }
  }, [listedMachines, homeMachineId, serverUrl]);

  const accountSection = accountConfig ? (
    <Card>
      {accountAuth.isSignedIn ? (
        <>
          <Text variant="headline">Your account devices</Text>
          <Text variant="callout" tone="secondary">
            View or unlink devices connected through your opensecond.ai account.
          </Text>
          <Button label="Open account devices" icon="person-circle-outline" variant="secondary" onPress={openEnvironmentSetup} block />
        </>
      ) : (
        <>
          <Text variant="headline">Set up a device</Text>
          <Text variant="callout" tone="secondary">
            {ENVIRONMENT_SETUP_SIGN_IN_MESSAGE}
          </Text>
          <Button label="Sign in to set up devices" icon="cloud-outline" variant="secondary" onPress={openEnvironmentSetup} block />
        </>
      )}
    </Card>
  ) : null;

  if (!hasServer) {
    return (
      <Screen scroll>
        <Card accent={colors.accent}>
          <Text variant="headline">Set up a Home computer</Text>
          <Text variant="callout" tone="secondary">
            You&apos;re using Ember Lite on your phone. Link a Mac, Windows, or Linux computer as Home for full tools, files, and background
            tasks.
          </Text>
          <Button label="Link a computer" icon="qr-code-outline" onPress={addDevice} block />
          <Button label="Download for computer" icon="download-outline" variant="secondary" onPress={openDownload} block />
        </Card>
        {accountSection}
      </Screen>
    );
  }

  if (page.isPending) return <Loading label="Checking your devices…" />;
  if (!page.data) {
    if (isOlderServer(page.error)) return <EmptyState icon="hardware-chip-outline" title="Not yet" message={olderServerText} />;
    return (
      <ErrorState
        message={page.error?.message ?? "Can't read your devices"}
        onRetry={() => inBackground(page.refetch(), "MachinesScreen: refetch")}
      />
    );
  }
  const accounts = state.data?.accounts;
  return (
    <Screen scroll {...pull}>
      <View style={{ flexDirection: "row", alignItems: "center", gap: spacing.md }}>
        <View style={{ flex: 1 }}>
          <Text variant="footnote" tone="secondary">
            {page.data.machines.length === 0 ? "No devices have reported yet" : countLine(page.data.machines)}
          </Text>
          <Text variant="caption" tone="secondary">
            {updatedLine(new Date(page.dataUpdatedAt))}
          </Text>
        </View>
        <Button
          label="Add a device"
          icon="add"
          variant="plain"
          onPress={addDevice}
          accessibilityLabel="Add a device: pair another computer"
        />
      </View>
      {page.isError ? (
        <Text variant="footnote" tone="warning">
          {`Can't refresh: ${page.error.message}`}
        </Text>
      ) : null}
      {page.data.thresholds
        ? page.data.machines.map((m) => (
            <MachineCard
              key={m.id}
              machine={m}
              limits={page.data.thresholds!}
              accounts={accountsOn(accounts, m)}
              isHome={isHomeDevice(m, { homeMachineId, serverHost: serverUrl, all: page.data.machines })}
            />
          ))
        : null}
      {cloudVmEnabled && cloudVms.data && cloudVms.data.vms.length > 0 ? (
        <View style={{ gap: spacing.sm }}>
          <Text variant="footnote" tone="secondary">
            Cloud VMs
          </Text>
          {cloudVms.data.vms.map((vm) => (
            <CloudVmCard
              key={vm.id}
              vm={vm}
              ui={cloudVmUi}
              busy={wakeVm.isPending || sleepVm.isPending}
              onWake={(id) => wakeVm.mutate({ id, request: { reason: "knock_to_wake", completeImmediately: true } })}
              onSleep={(id) => sleepVm.mutate({ id, request: { mode: "hibernate", completeImmediately: true } })}
              onOpenScreen={(selected) => navigation.navigate("LiveScreen", { vmId: selected.id, hostname: selected.hostname })}
            />
          ))}
        </View>
      ) : null}
      <Pressable
        accessibilityRole="button"
        accessibilityLabel="Add a device: pair another computer"
        onPress={addDevice}
        style={({ pressed }) => ({
          flexDirection: "row",
          alignItems: "center",
          justifyContent: "center",
          gap: spacing.xs,
          paddingVertical: spacing.md,
          borderRadius: radius.lg,
          borderWidth: 1,
          borderStyle: "dashed",
          borderColor: colors.border,
          opacity: pressed ? 0.6 : 1,
        })}
      >
        <Icon name="add-circle-outline" size={18} color={colors.textSecondary} />
        <Text tone="secondary">Add a device</Text>
      </Pressable>
      <Card>
        <Text variant="headline">Keep OpenSecond awake 24/7</Text>
        <Text variant="callout" tone="secondary">
          Tip: Add an always-on computer (like a Mac mini or Linux desktop) in Devices so Ember stays awake with full tools when your laptop
          sleeps.
        </Text>
        <Button label="Pair a computer" icon="hardware-chip-outline" variant="secondary" onPress={addDevice} block />
        <Button label="Download for computer" icon="download-outline" variant="plain" onPress={openDownload} />
      </Card>
      {accountSection}
    </Screen>
  );
}
