import { useState } from "react";
import { Alert, StyleSheet, View } from "react-native";
import type { InboundMemoryConfig } from "@/api";
import { SpacesSwitcher } from "@/features/team/HomeParts";
import type { RootScreenProps } from "@/navigation/types";
import { useConnections, useExternalMemory, usePrivacyIntake, useSetExternalMemory, useSetPrivacyIntake, useSpaces } from "@/state/spaces";
import { useTheme } from "@/theme";
import { EmptyState, ListRow, Loading, Screen, Section, Segmented, Text, Toggle, usePullRefresh } from "@/ui";
import { APPS_GROUPINGS, connectionStatus, groupConnections, privacyLine, withSpaceShared, type AppsGrouping } from "./model";

const failed = (title: string) => (error: unknown) => Alert.alert(title, error instanceof Error ? error.message : undefined);

/**
 * Apps: every app account you connected, more than one per app where you have them, grouped by Space or by app, with a
 * Space filter; then the two privacy switches: Local only (what comes in from your apps is read on your computer only)
 * and External memory (off until you opt a Space in). On a server without them, each says so and stays off.
 */
export function AppsScreen(_props: RootScreenProps<"Apps">) {
  const { spacing, warm } = useTheme();
  const [space, setSpace] = useState<number | null>(null);
  const [grouping, setGrouping] = useState<AppsGrouping>("space");
  const spaces = useSpaces();
  const connections = useConnections(space);
  const intake = usePrivacyIntake();
  const memory = useExternalMemory();
  const setIntake = useSetPrivacyIntake();
  const setMemory = useSetExternalMemory();
  const pull = usePullRefresh(() => Promise.all([connections.refetch(), intake.refetch(), memory.refetch(), spaces.refetch()]));

  if (connections.isPending) return <Loading label="Reading your apps" />;
  const list = connections.data?.connections ?? [];
  const pickedSpaces = space === null ? spaces.data?.spaces : spaces.data?.spaces.filter((s) => s.id === space);
  const sections = groupConnections(list, pickedSpaces, grouping);
  const localOnly = intake.data === undefined ? null : (intake.data?.localOnly ?? null);
  const memoryConfig: InboundMemoryConfig | null = memory.data ?? null;
  const saveMemory = (config: InboundMemoryConfig) => setMemory.mutate(config, { onError: failed("Couldn't change external memory") });

  return (
    <Screen scroll {...pull}>
      <SpacesSwitcher spaces={spaces.data?.spaces} value={space} onChange={setSpace} />
      <View style={{ paddingHorizontal: spacing.xs }}>
        <Segmented<AppsGrouping> accessibilityLabel="Group apps" value={grouping} options={APPS_GROUPINGS} onChange={setGrouping} />
      </View>
      {connections.data === null ? (
        <EmptyState
          icon="grid-outline"
          title="Apps need a newer OpenSecond"
          message="Update OpenSecond on your computer to see your apps here."
        />
      ) : sections.length === 0 ? (
        <EmptyState icon="grid-outline" title="No apps yet" message="Apps you connect on your computer show here, every account of each." />
      ) : (
        sections.map((section) => (
          <Section key={section.key} title={section.title} count={section.connections.length}>
            {section.connections.map((c) => {
              const status = connectionStatus(c);
              return (
                <ListRow
                  key={`${section.key}:${c.id}`}
                  icon="grid-outline"
                  title={c.account ? `${c.label} · ${c.account}` : c.label}
                  subtitle={status.text}
                  trailing={
                    status.waits ? <View testID={`apps-dot-${c.id}`} style={[styles.dot, { backgroundColor: warm.sun }]} /> : undefined
                  }
                />
              );
            })}
          </Section>
        ))
      )}
      <Section title="Privacy" footer="Both are kept on your computer, for every device signed in to it.">
        <ListRow
          icon="lock-closed-outline"
          title="Local only"
          subtitle={privacyLine("local", localOnly)}
          trailing={
            <Toggle
              label="Local only"
              value={localOnly === true}
              disabled={localOnly === null || setIntake.isPending}
              onChange={(on) => setIntake.mutate({ localOnly: on }, { onError: failed("Couldn't change Local only") })}
            />
          }
        />
        <ListRow
          icon="cloud-outline"
          title="External memory"
          subtitle={privacyLine("memory", memoryConfig ? memoryConfig.externalMemoryEnabled : null)}
          trailing={
            <Toggle
              label="External memory"
              value={memoryConfig?.externalMemoryEnabled === true}
              disabled={memoryConfig === null || setMemory.isPending}
              onChange={(on) => memoryConfig && saveMemory({ ...memoryConfig, externalMemoryEnabled: on })}
            />
          }
        />
      </Section>
      {memoryConfig?.externalMemoryEnabled && spaces.data?.spaces.length ? (
        <Section title="Shared memory" footer="Only the Spaces you turn on here can be read from outside.">
          {spaces.data.spaces.map((s) => (
            <ListRow
              key={s.id}
              title={s.name}
              trailing={
                <Toggle
                  label={`Share ${s.name}'s memory`}
                  value={memoryConfig.allowedSpaces.includes(s.id)}
                  onChange={(on) => saveMemory(withSpaceShared(memoryConfig, s.id, on))}
                />
              }
            />
          ))}
        </Section>
      ) : null}
      {memory.isError || intake.isError ? (
        <Text variant="footnote" tone="secondary">
          {"Couldn't read the privacy switches. Pull to try again."}
        </Text>
      ) : null}
    </Screen>
  );
}

const styles = StyleSheet.create({ dot: { width: 10, height: 10, borderRadius: 5 } });
