import { aboutYouTitle } from "@opensecond/ext-memory/aboutYou";
import { useNavigation } from "@react-navigation/native";
import Constants from "expo-constants";
import { useState } from "react";
import { Alert, Linking, Platform, View } from "react-native";
import { emberCalled } from "@/features/ember/name";
import { LookPicker } from "@/features/ember/LookPicker";
import { inBackground } from "@/log";
import type { RootScreenProps } from "@/navigation/types";
import { PluginSlot, usePluginEnabled } from "@/plugins";
import { sessionStore } from "@/services";
import { getMobilePerfSnapshot, mobilePerf, type ClientPerfSnapshot } from "@/state/clientPerf";
import { connectionDiagnosis, offlineReason } from "@/state/connection";
import { useConnection, useSession } from "@/state/hooks";
import { useOpenSecondState } from "@/state/queries";
import { useTheme } from "@/theme";
import { Button, Chip, ListRow, Screen, Section, SectionDynamic, Text, usePullRefresh } from "@/ui";
import { StageTag } from "@/ui/StageTag";
import { Appearance, RoomsList, SessionsLook } from "./Appearance";
import { BuiltinAiSection } from "./BuiltinAiSection";
import { BusySendModeSection } from "./BusySendMode";
import { ContextIndicatorSection } from "./ContextIndicator";
import { Devices, PairAnother } from "./Devices";
import { EmberHero } from "./EmberHero";
import { calledIn, groupStatus, type GroupId, type Now, type SettingsFocus } from "./entries";
import { Environments } from "./Environments";
import { ExtensionsSection } from "./ExtensionsSection";
import { FallbackServer } from "./FallbackServer";
import { PushRow } from "./PushRow";
import { Switches } from "./Switches";
import { productStage, storeLink, versionLine } from "./updates";
import { useSettingsNow } from "./useSettingsNow";

/** Where the agent's model sends what it reads, said once on Privacy. */
const dataFlow =
  "Your messages, and what your assistant reads to answer them (facts about you, mail, pages), go to the model you picked. " +
  "Gmail and Slack are read from their own servers. Phone alerts pass through Apple's push service.";

export interface PerfDiagnosticLine {
  readonly key: string;
  readonly kind: "span" | "counter";
  readonly title: string;
  readonly subtitle: string;
}

function formatDurationMs(ms: number): string {
  const safe = Number.isFinite(ms) && ms > 0 ? Math.round(ms) : 0;
  return `${safe}ms`;
}

/** Formats passive mobilePerf span summaries and counter entries into concise diagnostic rows. */
export function formatPerfDiagnosticLines(snapshot: ClientPerfSnapshot): PerfDiagnosticLine[] {
  const lines: PerfDiagnosticLine[] = [];
  for (const kind of Object.keys(snapshot.summaryByKind).sort((a, b) => a.localeCompare(b))) {
    const summary = snapshot.summaryByKind[kind];
    if (!summary || summary.count <= 0) continue;
    lines.push({
      key: `span:${kind}`,
      kind: "span",
      title: kind,
      subtitle: `p50 ${formatDurationMs(summary.p50Ms)} · p95 ${formatDurationMs(summary.p95Ms)} · max ${formatDurationMs(summary.maxMs)} · n=${summary.count}`,
    });
  }
  for (const name of Object.keys(snapshot.counters).sort((a, b) => a.localeCompare(b))) {
    const value = snapshot.counters[name];
    if (value === undefined || !Number.isFinite(value) || value === 0) continue;
    lines.push({
      key: `counter:${name}`,
      kind: "counter",
      title: `${name}: ${value}`,
      subtitle: "Counter",
    });
  }
  return lines;
}

/** One group of Settings on a screen of its own, built of the rows Settings had: how it stands first, then its rows. */
export function SettingsGroupScreen({ route }: RootScreenProps<"SettingsGroup">) {
  const { spacing } = useTheme();
  const { group, focus } = route.params;
  const now = useSettingsNow();
  const state = useOpenSecondState();
  const pull = usePullRefresh(state.refetch);
  // Your ember's card says how it stands, in the same words: its screen doesn't say it again above.
  const status = group === "ember" ? "" : groupStatus(group, now);
  return (
    <Screen scroll {...pull}>
      <View style={{ gap: spacing.lg }}>
        {status ? (
          <Text variant="footnote" tone="secondary">
            {status}
          </Text>
        ) : null}
        <GroupRows group={group} now={now} focus={focus} />
      </View>
    </Screen>
  );
}

function GroupRows({ group, now, focus }: { group: GroupId; now: Now; focus?: SettingsFocus }) {
  const renaming = focus === "ember-name";
  switch (group) {
    case "ember":
      return (
        <>
          <EmberHero now={now} renaming={renaming} />
          <BusySendModeSection />
          <ContextIndicatorSection />
          <OpensRows now={now} />
          <LookSection />
        </>
      );
    case "appearance":
      return (
        <>
          <Appearance />
          <RoomsList />
          <SessionsLook />
        </>
      );
    case "devices":
      return <DevicesRows />;
    case "extensions":
      return <ExtensionsRows />;
    case "connections":
      return <ConnectionsRows />;
    case "sharing":
      return <SharingRows />;
    case "privacy":
      return <PrivacyRows now={now} builtinAi={focus === "builtin-ai"} />;
    case "advanced":
      return <AdvancedRows />;
    case "account":
      return <Text tone="secondary">Your opensecond.ai account opens from More.</Text>;
  }
}

/** Your ember's look, below its card and what it opens: the same theme as Appearance. */
function LookSection() {
  const { spacing } = useTheme();
  return (
    <Section title="Look" subtitle="Also in Appearance. Syncs to your other devices.">
      <View key="look" style={{ padding: spacing.md }}>
        <LookPicker />
      </View>
    </Section>
  );
}

/** What it thinks with and what it knows, each called by the ember's name: rows that open their screens. */
function OpensRows({ now }: { now: Now }) {
  const navigate = useNavigate();
  const memoryEnabled = usePluginEnabled("memory");
  const agentsEnabled = usePluginEnabled("agents");
  const called = calledIn(now);
  const knows = now.facts === undefined ? "Facts, and lessons from your corrections" : `${now.facts} things`;
  return (
    <>
      <Section title={`What ${called} thinks with`}>
        <ListRow
          key="thinks"
          icon="key-outline"
          title="Model provider"
          subtitle={now.provider ?? "Looking…"}
          onPress={() => navigate("Credentials")}
        />
        <ListRow
          key="model"
          icon="sparkles-outline"
          title="Assistant's model"
          subtitle={now.model ?? "Claude or Gemini, for every channel; a channel can have its own"}
          onPress={() => navigate("EmberModel")}
        />
        <ListRow
          key="providers"
          icon="layers-outline"
          title="Providers & Failover pools"
          subtitle={now.pools ?? "Each device's logins, keys, pools, and failover order"}
          onPress={() => navigate("Providers")}
        />
        <ListRow
          key="failover-history"
          icon="swap-horizontal-outline"
          title="Failover history"
          subtitle="Recent switches, continuation outcomes, and cooldown resets"
          onPress={() => navigate("FailoverHistory")}
        />
      </Section>
      {memoryEnabled ? (
        <Section title={`What ${called} knows`}>
          <ListRow
            key="about"
            icon="book-outline"
            title="About you"
            subtitle={now.lessons > 0 ? `${knows} · ${now.lessons} lessons to review` : knows}
            onPress={() => navigate("AboutYou")}
          />
        </Section>
      ) : null}
      {agentsEnabled ? (
        <Section title="Agents">
          <ListRow
            key="agents"
            icon="people-outline"
            title="Agents"
            subtitle="Personas, approvers, approval policies and trusted requesters"
            onPress={() => navigate("Agents")}
          />
        </Section>
      ) : null}
    </>
  );
}

/** Opens one of the screens a group's rows lead to. */
function useNavigate() {
  const navigation = useNavigation();
  return (screen: "Credentials" | "EmberModel" | "Providers" | "FailoverHistory" | "AboutYou" | "Agents" | "Machines" | "Notifications") =>
    navigation.navigate(screen);
}

function ExtensionsRows() {
  const serverUrl = useSession((s) => s.serverUrl);
  const navigation = useNavigation();
  if (serverUrl === null) {
    return (
      <Section title="Extensions" footer="Official extensions live on your Home computer and turn on or off without restarting.">
        <ListRow
          key="link-home"
          icon="qr-code-outline"
          title="Link a Home computer"
          subtitle="Pair your Mac, Windows, or Linux computer to manage Tasks, Calendar, Diary, and other extensions"
          onPress={() => navigation.navigate("AddServer", { role: "server" })}
        />
      </Section>
    );
  }
  return <ExtensionsSection />;
}

function ConnectionsRows() {
  const serverUrl = useSession((s) => s.serverUrl);
  const navigation = useNavigation();
  if (serverUrl === null) {
    return (
      <Section title="Connections" footer="Data sources, Chrome profiles, and tool servers connect through your Home computer.">
        <ListRow
          key="link-home"
          icon="qr-code-outline"
          title="Link a Home computer"
          subtitle="Pair your Mac, Windows, or Linux computer to connect Gmail, Slack, and tools"
          onPress={() => navigation.navigate("AddServer", { role: "server" })}
        />
      </Section>
    );
  }
  return (
    <>
      <PluginSlot slot="settings_panel" context={{ group: "connections" }} bare />
      <Environments show="sources" />
      <Switches />
    </>
  );
}

/** Devices: this phone's alerts, the signed-in devices, pairing another, and Home/connected devices. */
function DevicesRows() {
  const called = emberCalled(useOpenSecondState().data);
  const signedIn = useSession((s) => s.status === "signedIn");
  const serverUrl = useSession((s) => s.serverUrl);
  const state = useOpenSecondState();
  const navigation = useNavigation();
  const navigate = useNavigate();
  return (
    <>
      {signedIn ? (
        <Section title="This phone">
          <PushRow key="push" />
          <ListRow
            key="room-notifications"
            icon="notifications-outline"
            title="Channel notifications"
            subtitle="Per-channel mode, urgency, sound, preview, and custom icon"
            onPress={() => navigate("Notifications")}
          />
          <SectionDynamic key="health-slot">
            <PluginSlot slot="settings_panel" context={{ group: "devices", sectionRow: true }} bare />
          </SectionDynamic>
        </Section>
      ) : null}
      <Devices auth={state.data?.auth} />
      {signedIn ? <PairAnother /> : null}
      <Section title={`Devices ${called} works on`}>
        {serverUrl === null ? (
          <ListRow
            key="link-home"
            icon="qr-code-outline"
            title="Link a Home computer"
            subtitle="Pair your Mac, Windows, or Linux computer for full tools"
            onPress={() => navigation.navigate("AddServer", { role: "server" })}
          />
        ) : null}
        <ListRow
          key="machines"
          icon="hardware-chip-outline"
          title="Devices"
          subtitle="Home and other computers: online or asleep, accounts, CPU, memory, sessions"
          onPress={() => navigate("Machines")}
        />
      </Section>
    </>
  );
}

/** Sharing: only you, today, and how it is set up for now. */
function SharingRows() {
  const called = emberCalled(useOpenSecondState().data);
  return (
    <Section footer="Today sharing is set up through your server's API, for developers. Inviting someone from here comes next.">
      <ListRow
        key="only"
        icon="people-outline"
        title={`Only you can talk to ${called}`}
        subtitle="Sharing lets someone else ask it things, within limits you set."
        trailing={<Chip label="Early preview" />}
      />
    </Section>
  );
}

/** Privacy: how the built-in AI runs (with a Home computer), what your ember knows, and where your data goes. */
function PrivacyRows({ now, builtinAi }: { now: Now; builtinAi: boolean }) {
  const navigate = useNavigate();
  const serverUrl = useSession((s) => s.serverUrl);
  const memoryEnabled = usePluginEnabled("memory");
  return (
    <>
      {serverUrl !== null ? <BuiltinAiSection highlight={builtinAi} /> : null}
      {memoryEnabled ? (
        <Section footer={dataFlow}>
          <ListRow
            key="about"
            icon="book-outline"
            title={aboutYouTitle}
            subtitle={now.facts === undefined ? "Fix or forget any of it" : `${now.facts} things · fix or forget any`}
            onPress={() => navigate("AboutYou")}
          />
        </Section>
      ) : (
        <Text variant="footnote" tone="secondary">
          {dataFlow}
        </Text>
      )}
    </>
  );
}

/** Advanced: where the ember lives, the fallback server, diagnostics, this app's version and the store its updates come through, where your ember works, signing this phone out. */
function AdvancedRows() {
  const signedIn = useSession((s) => s.status === "signedIn");
  const serverUrl = useSession((s) => s.serverUrl);
  const machineId = useSession((s) => s.machineId);
  const state = useOpenSecondState();
  const diagnosis = useConnection(connectionDiagnosis);
  const noInternet = diagnosis === "offline_no_internet";
  const offline = useConnection(offlineReason);
  const config = Constants.expoConfig;
  const build = Platform.OS === "ios" ? config?.ios?.buildNumber : config?.android?.versionCode;
  const store = storeLink(Platform.OS);
  const openStore = () =>
    inBackground(
      Linking.openURL(store.url).catch(() => Linking.openURL(store.fallback)),
      "Settings: open the store",
    );
  const signOut = () =>
    Alert.alert("Sign out this phone?", "This phone forgets its session. You'll need a new pairing code to sign in again.", [
      { text: "Cancel", style: "cancel" },
      { text: "Sign out", style: "destructive", onPress: () => inBackground(sessionStore.getState().signOut(), "Settings: signOut") },
    ]);
  const mode = state.data?.auth?.mode;
  const called = emberCalled(state.data);
  const [perfSnapshot, setPerfSnapshot] = useState<ClientPerfSnapshot>(() => getMobilePerfSnapshot());
  const perfLines = formatPerfDiagnosticLines(perfSnapshot);
  const hasPerfData = perfLines.length > 0;
  const refreshPerf = () => setPerfSnapshot(getMobilePerfSnapshot());
  const clearPerf = () => {
    mobilePerf.clear();
    setPerfSnapshot(getMobilePerfSnapshot());
  };
  return (
    <>
      <Section title={`Where ${called} lives`}>
        <ListRow
          key="server"
          icon="server-outline"
          title="Home computer"
          subtitle={serverUrl ?? "None yet: using Ember Lite on this phone"}
        />
        <ListRow
          key="version"
          icon="information-circle-outline"
          title="App version"
          subtitle={versionLine(config?.version, build)}
          trailing={productStage ? <StageTag word={productStage} /> : undefined}
        />
        <ListRow key="store" icon="download-outline" title={store.title} onPress={openStore} />
      </Section>
      {signedIn ? <FallbackServer /> : null}
      <Section title="Diagnostics">
        <ListRow
          key="connection"
          icon={offline ? "cloud-offline-outline" : "cloud-done-outline"}
          title={
            noInternet
              ? "No internet connection"
              : offline
                ? `Can't reach ${called}`
                : state.data
                  ? "Connected"
                  : serverUrl !== null
                    ? `Reaching ${called}…`
                    : "Ember Lite (no Home linked)"
          }
          subtitle={noInternet ? "Your phone appears to be offline" : (offline ?? undefined)}
        />
        {mode ? (
          <ListRow
            key="mode"
            icon="lock-closed-outline"
            title="Sign-in mode"
            subtitle={mode === "enforce" ? "Required" : "Not required yet"}
          />
        ) : null}
        {machineId ? (
          // The id its key proved at pairing, to compare with the one the server prints.
          <ListRow key="machine" icon="finger-print-outline" title="Device id" subtitle={machineId} />
        ) : null}
      </Section>
      <Section
        title="Client performance"
        footer={
          perfSnapshot.totalRecorded > 0
            ? `${perfSnapshot.totalRecorded} spans recorded · buffer ${perfSnapshot.spans.length}/${perfSnapshot.capacity}`
            : "Passive on-device timing spans and counters."
        }
      >
        {hasPerfData ? (
          perfLines.map((line) => (
            <ListRow
              key={line.key}
              icon={line.kind === "span" ? "speedometer-outline" : "pulse-outline"}
              title={line.title}
              subtitle={line.subtitle}
            />
          ))
        ) : (
          <ListRow
            key="perf-empty"
            icon="speedometer-outline"
            title="No spans recorded yet"
            subtitle="Metrics appear here as you switch rooms, search, and sync"
          />
        )}
        <ListRow
          key="perf-refresh"
          icon="refresh-outline"
          title="Refresh metrics"
          subtitle="Read the latest local performance snapshot"
          onPress={refreshPerf}
          opens={false}
        />
        {hasPerfData ? (
          <ListRow
            key="perf-clear"
            icon="trash-outline"
            title="Clear metrics"
            subtitle="Reset recorded spans and counters"
            onPress={clearPerf}
            opens={false}
            destructive
          />
        ) : null}
      </Section>
      {serverUrl !== null ? <Environments show="workplaces" /> : null}
      {signedIn ? <Button label="Sign out" variant="destructive" icon="log-out-outline" onPress={signOut} /> : null}
    </>
  );
}
