import { useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import type { RootScreenProps } from "@/navigation/types";
import { usePluginEnabled } from "@/plugins";
import { prefsStore } from "@/services";
import { usePrefs, useRoomNotificationsStore } from "@/state/hooks";
import { useTheme } from "@/theme";
import { LightSwitch, Text } from "@/ui";
import { SettingsCard, SettingsLabel, SettingsRow } from "@/ui/SettingsCard";
import { pathOf } from "./entries";
import { search, suggestions, type Row } from "./find";
import { FloatingPage, SearchField, useFloatingChrome } from "./FloatingPage";
import { frontDoorSections, type FrontDoorTo } from "./frontDoor";
import { PushRow } from "./PushRow";
import { useSettingsNow } from "./useSettingsNow";

/** Morning or Evening from the sun-and-moon switch, kept on this phone. */
const pickLight = (light: "light" | "dark") => prefsStore.getState().setLight(light === "dark" ? "evening" : "morning");

/**
 * Settings' front door under the floating chrome: the sun-and-moon switch at the top right, a sand search over every
 * setting, then the groups as white cards under their labels (General, Where it runs, Memory & privacy, Notifications,
 * System), each row an icon tile, a title, its line and a chevron, and the suggestions after them.
 */
export function SettingsScreen({ navigation }: RootScreenProps<"Settings">) {
  const { colors } = useTheme();
  useFloatingChrome(navigation);
  const now = useSettingsNow();
  const homeDeviceName = usePrefs((s) => s.homeDeviceName);
  const customRooms = useRoomNotificationsStore((s) => Object.keys(s.byRoom).length);
  const memoryEnabled = usePluginEnabled("memory");
  const agentsEnabled = usePluginEnabled("agents");
  const [query, setQuery] = useState("");
  const typed = query.trim() !== "";
  const found = typed ? search(query, now, { memoryEnabled, agentsEnabled }) : null;
  const rows = found ? found.rows : suggestions(now, { memoryEnabled, agentsEnabled });
  const open = (to: FrontDoorTo) => {
    if ("group" in to) navigation.navigate("SettingsGroup", to.focus ? { group: to.group, focus: to.focus } : { group: to.group });
    else if (to.screen === "Account") navigation.navigate("Account");
    else if (to.screen === "Notifications") navigation.navigate("Notifications");
    else if (to.screen === "Apps") navigation.navigate("Apps");
    else navigation.navigate(to.screen);
  };
  const sections = frontDoorSections(now, { homeDeviceName, customRooms, memoryEnabled, agentsEnabled });

  return (
    <FloatingPage
      testID="settings"
      title="Settings"
      onBack={navigation.goBack}
      right={<LightSwitch testID="settings-light" onPick={pickLight} />}
    >
      <SearchField
        testID="settings-search"
        value={query}
        onChangeText={setQuery}
        placeholder="Search settings"
        accessibilityLabel="Search settings"
        onSubmit={() => {
          const top = rows[0];
          if (top) open(top.entry.to);
        }}
      />
      {typed ? (
        <>
          {found?.nothing ? (
            <Text tone="secondary" style={styles.nothing}>
              Nothing called that. These are the closest.
            </Text>
          ) : null}
          {rows.length > 0 ? (
            <SettingsCard testID="settings-results" style={styles.results}>
              {rows.map((row) => (
                <ResultRow key={row.entry.id} row={row} accent={colors.accent} onPress={() => open(row.entry.to)} />
              ))}
            </SettingsCard>
          ) : null}
        </>
      ) : (
        <>
          {sections.map((section) => (
            <View key={section.title}>
              <SettingsLabel>{section.title}</SettingsLabel>
              <SettingsCard testID={`settings-section-${section.title}`}>
                {section.rows.map((row) =>
                  row.push ? (
                    <PushRow key={row.key} />
                  ) : (
                    <SettingsRow
                      key={row.key}
                      testID={`settings-row-${row.key}`}
                      icon={row.icon}
                      title={row.title}
                      subtitle={row.subtitle}
                      meta={row.meta}
                      chevron={!row.lightSwitch}
                      trailing={row.lightSwitch ? <LightSwitch compact testID="settings-appearance-light" onPick={pickLight} /> : undefined}
                      onPress={() => open(row.to)}
                    />
                  ),
                )}
              </SettingsCard>
            </View>
          ))}
          {rows.length > 0 ? (
            <View>
              <SettingsLabel>Suggested</SettingsLabel>
              <SettingsCard testID="settings-suggested">
                {rows.map((row) => (
                  <ResultRow key={row.entry.id} row={row} accent={colors.accent} onPress={() => open(row.entry.to)} />
                ))}
              </SettingsCard>
            </View>
          ) : null}
        </>
      )}
    </FloatingPage>
  );
}

/** A suggestion or a result: its icon tile, its title with the match marked, its line, and where it lives. */
function ResultRow({ row, accent, onPress }: { row: Row; accent: string; onPress: () => void }) {
  return (
    <SettingsRow
      icon={row.icon}
      title={marked(row, accent)}
      subtitle={row.line}
      meta={pathOf(row.entry)}
      accessibilityLabel={`${row.title}, ${row.line}, in ${pathOf(row.entry)}`}
      onPress={onPress}
    />
  );
}

/** The title, its matched parts in the accent. */
function marked(row: Row, accent: string): ReactNode {
  if (row.marks.length === 0) return row.title;
  const parts: ReactNode[] = [];
  let at = 0;
  for (const [start, end] of row.marks) {
    if (start < at) continue;
    parts.push(row.title.slice(at, start));
    parts.push(
      <Text key={start} weight="600" style={{ color: accent }}>
        {row.title.slice(start, end)}
      </Text>,
    );
    at = end;
  }
  parts.push(row.title.slice(at));
  return parts;
}

const styles = StyleSheet.create({
  nothing: { marginTop: 15, paddingHorizontal: 6 },
  results: { marginTop: 12 },
});
