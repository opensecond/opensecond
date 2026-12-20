import { useState } from "react";
import { Alert, StyleSheet, View } from "react-native";
import type { InboundMemoryConfig } from "@/api";
import { FloatingPage, SearchField, useFloatingChrome } from "@/features/settings/FloatingPage";
import { SpacesSwitcher } from "@/features/team/HomeParts";
import type { RootScreenProps } from "@/navigation/types";
import { useConnections, useExternalMemory, usePrivacyIntake, useSetExternalMemory, useSetPrivacyIntake, useSpaces } from "@/state/spaces";
import { useTheme } from "@/theme";
import { EmptyState, GlassCircle, Loading, Text, usePullRefresh } from "@/ui";
import { IconTile, SettingsCard, SettingsLabel, SettingsSwitch } from "@/ui/SettingsCard";
import { AppsByApp, BrowseRow, MemorySpaces, PrivacyWall, Segments, SpaceCard, TextTabs } from "./AppsParts";
import {
  APPS_GROUPINGS,
  groupConnections,
  matchApps,
  privacyLine,
  privateChatsTitle,
  withSpaceShared,
  type AppsGrouping,
  type AppsView,
} from "./model";

const failed = (title: string) => (error: unknown) => Alert.alert(title, error instanceof Error ? error.message : undefined);

/**
 * Apps, under the floating chrome: Yours (every app account you connected, grouped by app, an app's accounts in a sand
 * table under it, or by Space with the Spaces filter) with the mint privacy wall and its Local only switch; and Browse
 * (find an app of yours, see it added or waiting to be connected, and External memory sharing with the Spaces opted in).
 * On a server without the privacy switches, each says so and stays off.
 */
export function AppsScreen({ navigation }: RootScreenProps<"Apps">) {
  const { colors } = useTheme();
  useFloatingChrome(navigation);
  const [view, setView] = useState<AppsView>("yours");
  const [space, setSpace] = useState<number | null>(null);
  const [grouping, setGrouping] = useState<AppsGrouping>("app");
  const [query, setQuery] = useState("");
  const spaces = useSpaces();
  const connections = useConnections(space);
  const intake = usePrivacyIntake();
  const memory = useExternalMemory();
  const setIntake = useSetPrivacyIntake();
  const setMemory = useSetExternalMemory();
  const pull = usePullRefresh(() => Promise.all([connections.refetch(), intake.refetch(), memory.refetch(), spaces.refetch()]));

  const list = connections.data?.connections ?? [];
  const pickedSpaces = space === null ? spaces.data?.spaces : spaces.data?.spaces.filter((s) => s.id === space);
  const sections = groupConnections(list, pickedSpaces, grouping);
  const byApp = groupConnections(list, null, "app");
  const localOnly = intake.data === undefined ? null : (intake.data?.localOnly ?? null);
  const memoryConfig: InboundMemoryConfig | null = memory.data ?? null;
  const saveMemory = (config: InboundMemoryConfig) => setMemory.mutate(config, { onError: failed("Couldn't change external memory") });
  // By app lists every account; the Spaces filter belongs to By space.
  const pickGrouping = (next: AppsGrouping) => {
    setGrouping(next);
    if (next === "app") setSpace(null);
  };
  const connectOnComputer = (name: string) =>
    Alert.alert(`Connect ${name}`, `Finish connecting ${name} in OpenSecond on your computer. It shows as added here once it works.`);

  const empty =
    connections.data === null ? (
      <EmptyState
        icon="grid-outline"
        title="Apps need a newer OpenSecond"
        message="Update OpenSecond on your computer to see your apps here."
      />
    ) : list.length === 0 ? (
      <EmptyState icon="grid-outline" title="No apps yet" message="Apps you connect on your computer show here, every account of each." />
    ) : null;

  return (
    <FloatingPage
      testID="apps"
      title="Apps"
      onBack={navigation.goBack}
      right={<GlassCircle testID="apps-add" icon="add-outline" label="Add an app" onPress={() => setView("browse")} />}
      {...pull}
    >
      <Segments<AppsView>
        testID="apps-view"
        accessibilityLabel="Your apps or browse"
        value={view}
        onChange={setView}
        options={[
          { value: "yours", label: "Yours", count: connections.data ? list.length : null },
          { value: "browse", label: "Browse" },
        ]}
      />
      {connections.isPending ? (
        <View style={styles.loading}>
          <Loading label="Reading your apps" />
        </View>
      ) : view === "yours" ? (
        <>
          <TextTabs<AppsGrouping> accessibilityLabel="Group apps" value={grouping} options={APPS_GROUPINGS} onChange={pickGrouping} />
          {grouping === "space" ? (
            <View style={styles.bleed}>
              <SpacesSwitcher spaces={spaces.data?.spaces} value={space} onChange={setSpace} />
            </View>
          ) : null}
          {empty ??
            (grouping === "app" ? (
              <AppsByApp sections={sections} />
            ) : sections.length === 0 ? (
              <Text tone="secondary" style={styles.note}>
                No apps in this Space yet.
              </Text>
            ) : (
              sections.map((section, i) => (
                <View key={section.key}>
                  {i > 0 || spaces.data?.spaces.length ? (
                    <SettingsLabel note={String(section.connections.length)}>{section.title}</SettingsLabel>
                  ) : null}
                  <SpaceCard section={section} />
                </View>
              ))
            ))}
          <PrivacyWall
            title={privateChatsTitle(list)}
            localOnly={localOnly}
            line={privacyLine("local", localOnly)}
            disabled={localOnly === null || setIntake.isPending}
            onChange={(on) => setIntake.mutate({ localOnly: on }, { onError: failed("Couldn't change Local only") })}
          />
        </>
      ) : (
        <>
          <View style={styles.search}>
            <SearchField
              testID="apps-search"
              value={query}
              onChangeText={setQuery}
              placeholder="Search your apps"
              accessibilityLabel="Search your apps"
            />
          </View>
          {empty ?? (
            <SettingsCard testID="apps-browse" style={styles.browse}>
              {matchApps(byApp, query).map((s) => (
                <BrowseRow key={s.key} section={s} onConnect={() => connectOnComputer(s.title)} />
              ))}
            </SettingsCard>
          )}
          {list.length > 0 && matchApps(byApp, query).length === 0 ? (
            <Text tone="secondary" style={styles.note}>
              {`None of your apps is called “${query.trim()}”.`}
            </Text>
          ) : null}
          <Text style={[styles.note, styles.foot, { color: colors.textTertiary }]}>
            New apps and MCP servers are added on your computer.
          </Text>
          <SettingsLabel note="Off by default">External memory sharing</SettingsLabel>
          <SettingsCard testID="apps-memory">
            <View style={styles.memory}>
              <View style={styles.memoryTop}>
                <IconTile icon="share-social-outline" />
                <View style={styles.memoryText}>
                  <Text style={[styles.memoryTitle, { color: colors.text }]}>Share with external AI apps</Text>
                  <Text style={[styles.memoryLine, { color: colors.textSecondary }]}>
                    {privacyLine("memory", memoryConfig ? memoryConfig.externalMemoryEnabled : null)}
                  </Text>
                </View>
                <SettingsSwitch
                  testID="apps-external-memory"
                  label="External memory"
                  value={memoryConfig?.externalMemoryEnabled === true}
                  disabled={memoryConfig === null || setMemory.isPending}
                  onChange={(on) => memoryConfig && saveMemory({ ...memoryConfig, externalMemoryEnabled: on })}
                />
              </View>
              {memoryConfig?.externalMemoryEnabled && spaces.data?.spaces.length ? (
                <MemorySpaces
                  spaces={spaces.data.spaces}
                  allowed={memoryConfig.allowedSpaces}
                  onToggle={(id, on) => saveMemory(withSpaceShared(memoryConfig, id, on))}
                />
              ) : null}
            </View>
          </SettingsCard>
          {memoryConfig?.externalMemoryEnabled ? (
            <Text style={[styles.note, { color: colors.textTertiary }]}>Only the Spaces you turn on here can be read from outside.</Text>
          ) : null}
        </>
      )}
      {memory.isError || intake.isError ? (
        <Text variant="footnote" tone="secondary" style={styles.note}>
          {"Couldn't read the privacy switches. Pull to try again."}
        </Text>
      ) : null}
    </FloatingPage>
  );
}

const styles = StyleSheet.create({
  loading: { paddingVertical: 48 },
  bleed: { marginHorizontal: -16, marginBottom: 4 },
  note: { fontSize: 13, lineHeight: 18, paddingHorizontal: 6, marginTop: 10 },
  foot: { marginTop: 8 },
  search: { marginTop: 10 },
  browse: { marginTop: 10 },
  memory: { padding: 13 },
  memoryTop: { flexDirection: "row", alignItems: "center", gap: 12 },
  memoryText: { flex: 1, minWidth: 0 },
  memoryTitle: { fontSize: 15, lineHeight: 20, fontWeight: "600", letterSpacing: -0.27 },
  memoryLine: { fontSize: 12.5, lineHeight: 17, marginTop: 1 },
});
