import * as Haptics from "expo-haptics";
import { useState } from "react";
import { Alert, Pressable, ScrollView, StyleSheet, View } from "react-native";
import type { PoolDraft } from "./pools";
import {
  buildPoolWrite,
  compatibleInstances,
  draftMemberFromInstance,
  familyChoices,
  moveMember,
  newPoolDraft,
  poolDraftFromView,
  validatePoolDraft,
} from "./pools";
import { deviceLabel, readError } from "./list";
import { formatLimitedUntil } from "@/features/ember/runtime";
import { inBackground } from "@/log";
import type { RootScreenProps } from "@/navigation/types";
import { useCreatePool, useDeletePool, usePool, useProviders, useUpdatePool } from "@/state/queries";
import { minTap, useTheme } from "@/theme";
import { Button, Chip, ErrorState, Icon, ListRow, Loading, PickChip, Screen, Section, Text, TextField, Toggle, usePullRefresh } from "@/ui";
import { ProviderBadge } from "./ProviderBadge";

const COOLDOWN_PRESETS: readonly { secs: string; label: string }[] = [
  { secs: "60", label: "1m" },
  { secs: "300", label: "5m" },
  { secs: "900", label: "15m" },
  { secs: "3600", label: "1h" },
  { secs: "14400", label: "4h" },
];

/**
 * Create or edit a failover pool of compatible provider instances:
 * label, continuation family, optional device scope, group rules, relinking & cooldown,
 * and ordered member controls (↑/↓ move, opt-in, enabled, add compatible, delete pool).
 */
export function PoolEditorScreen({ navigation, route }: RootScreenProps<"PoolEditor">) {
  const { colors, radius, spacing } = useTheme();
  const poolId = route.params?.id;
  const isEditing = Boolean(poolId);

  const providers = useProviders();
  const poolQuery = usePool(poolId ?? "", isEditing);
  const createPool = useCreatePool();
  const updatePool = useUpdatePool();
  const deletePool = useDeletePool();

  const pull = usePullRefresh(() => (isEditing ? Promise.all([providers.refetch(), poolQuery.refetch()]) : providers.refetch()));

  const [editedDraft, setEditedDraft] = useState<PoolDraft | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);

  if (providers.isPending || (isEditing && poolQuery.isPending)) return <Loading />;
  if (providers.isError) {
    return (
      <ErrorState message={readError(providers.error)} onRetry={() => inBackground(providers.refetch(), "PoolEditor: refetchProviders")} />
    );
  }
  if (isEditing && poolQuery.isError) {
    return <ErrorState message={readError(poolQuery.error)} onRetry={() => inBackground(poolQuery.refetch(), "PoolEditor: refetchPool")} />;
  }

  const instances = providers.data.instances;
  const seed =
    route.params?.seedInstanceId && route.params?.seedDevice
      ? { id: route.params.seedInstanceId, device: route.params.seedDevice }
      : undefined;
  const baseDraft = isEditing && poolQuery.data ? poolDraftFromView(poolQuery.data) : newPoolDraft(instances, seed);
  const draft = editedDraft ?? baseDraft;

  const updateDraft = (updater: (current: PoolDraft) => PoolDraft) => {
    setSaveError(null);
    setEditedDraft((prev) => updater(prev ?? baseDraft));
  };

  const families = familyChoices(instances);
  const deviceSet = new Set<string>();
  for (const inst of instances) deviceSet.add(inst.device);
  for (const dev of providers.data.devices ?? []) deviceSet.add(dev);
  const devices = [...deviceSet];

  const compatible = compatibleInstances(instances, draft.continuationFamily, draft.device, draft.members);
  const validation = validatePoolDraft(draft, instances);
  const saving = createPool.isPending || updatePool.isPending || deletePool.isPending;

  const save = () => {
    if (!validation.valid || saving) return;
    setSaveError(null);
    const body = buildPoolWrite(draft);
    if (isEditing && poolId) {
      updatePool.mutate(
        { id: poolId, body },
        {
          onSuccess: () => navigation.goBack(),
          onError: (err) => setSaveError(readError(err)),
        },
      );
    } else {
      createPool.mutate(body, {
        onSuccess: () => navigation.goBack(),
        onError: (err) => setSaveError(readError(err)),
      });
    }
  };

  const confirmDelete = () => {
    if (!poolId) return;
    Alert.alert(
      `Delete "${draft.label || "pool"}"?`,
      "Sessions pinned to this pool will fall back cleanly on the next turn. Provider instances themselves stay configured.",
      [
        { text: "Cancel", style: "cancel" },
        {
          text: "Delete pool",
          style: "destructive",
          onPress: () =>
            deletePool.mutate(poolId, {
              onSuccess: () => navigation.goBack(),
              onError: (err) => setSaveError(readError(err)),
            }),
        },
      ],
    );
  };

  return (
    <Screen scroll {...pull}>
      <View style={{ gap: spacing.lg }}>
        <Section
          title="Pool details"
          footer="Members in a pool must belong to the same continuation family so transcripts and sessions fail over cleanly."
        >
          <View key="label" style={{ padding: spacing.md, gap: spacing.xs }}>
            <Text variant="footnote" tone="secondary">
              Label
            </Text>
            <TextField
              value={draft.label}
              onChangeText={(label) => updateDraft((d) => ({ ...d, label }))}
              placeholder="e.g. Home Claude pool"
              maxLength={60}
              accessibilityLabel="Pool label"
            />
            {validation.labelError ? (
              <Text variant="caption" tone="warning">
                {validation.labelError}
              </Text>
            ) : null}
          </View>

          <View key="family" style={{ padding: spacing.md, gap: spacing.xs }}>
            <Text variant="footnote" tone="secondary">
              Continuation family
            </Text>
            {families.length > 0 ? (
              <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={{ gap: spacing.xs }}>
                {families.map((choice) => (
                  <PickChip
                    key={choice.family}
                    label={choice.label}
                    selected={draft.continuationFamily === choice.family}
                    accessibilityLabel={`Continuation family ${choice.label}`}
                    onPress={() => {
                      if (isEditing || draft.continuationFamily === choice.family) return;
                      updateDraft((d) => ({
                        ...d,
                        continuationFamily: choice.family,
                        driver: choice.driver,
                        members: [],
                      }));
                    }}
                  />
                ))}
              </ScrollView>
            ) : (
              <Text variant="footnote" tone="secondary">
                {draft.continuationFamily}
              </Text>
            )}
            {isEditing ? (
              <Text variant="caption" tone="secondary">
                Family cannot change after pool creation.
              </Text>
            ) : null}
          </View>

          <View key="device" style={{ padding: spacing.md, gap: spacing.xs }}>
            <Text variant="footnote" tone="secondary">
              Device scope
            </Text>
            <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={{ gap: spacing.xs }}>
              <PickChip
                key="any-device"
                label="Any device"
                selected={draft.device === null}
                accessibilityLabel="Any device scope"
                onPress={() => updateDraft((d) => ({ ...d, device: null }))}
              />
              {devices.map((device) => (
                <PickChip
                  key={device}
                  label={deviceLabel(device)}
                  selected={draft.device === device}
                  accessibilityLabel={`Device scope ${deviceLabel(device)}`}
                  onPress={() => updateDraft((d) => ({ ...d, device }))}
                />
              ))}
            </ScrollView>
          </View>

          <ListRow
            key="enabled"
            title="Pool enabled"
            subtitle={draft.enabled ? "Active for channels and sessions" : "Paused: bypassed during selection"}
            trailing={<Toggle value={draft.enabled} onChange={(enabled) => updateDraft((d) => ({ ...d, enabled }))} label="Pool enabled" />}
          />
        </Section>

        <Section title="Failover & continuation">
          <View key="groups" style={{ padding: spacing.md, gap: spacing.xs }}>
            <Text variant="footnote" tone="secondary">
              Work groups (comma-separated)
            </Text>
            <TextField
              value={draft.groupsText}
              onChangeText={(groupsText) => updateDraft((d) => ({ ...d, groupsText }))}
              placeholder="e.g. client, heavy"
              autoCapitalize="none"
              autoCorrect={false}
              accessibilityLabel="Pool work groups"
            />
          </View>

          <ListRow
            key="groupsOnly"
            title="Groups only"
            subtitle="Take only threads and channels tagged with matching groups"
            trailing={
              <Toggle value={draft.groupsOnly} onChange={(groupsOnly) => updateDraft((d) => ({ ...d, groupsOnly }))} label="Groups only" />
            }
          />

          <ListRow
            key="relink"
            title="Relink transcripts on failover"
            subtitle="Continue conversations on the next member instead of starting a blank thread"
            trailing={
              <Toggle
                value={draft.relinkOnFailover}
                onChange={(relinkOnFailover) => updateDraft((d) => ({ ...d, relinkOnFailover }))}
                label="Relink transcripts on failover"
              />
            }
          />

          <View key="cooldown" style={{ padding: spacing.md, gap: spacing.sm }}>
            <Text variant="footnote" tone="secondary">
              Cooldown duration (60–86400 seconds)
            </Text>
            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: spacing.xs }}>
              {COOLDOWN_PRESETS.map((preset) => (
                <PickChip
                  key={preset.secs}
                  label={preset.label}
                  selected={draft.cooldownSecsText.trim() === preset.secs}
                  accessibilityLabel={`Cooldown ${preset.label}`}
                  onPress={() => updateDraft((d) => ({ ...d, cooldownSecsText: preset.secs }))}
                />
              ))}
            </View>
            <TextField
              value={draft.cooldownSecsText}
              onChangeText={(cooldownSecsText) => updateDraft((d) => ({ ...d, cooldownSecsText }))}
              keyboardType="number-pad"
              accessibilityLabel="Cooldown seconds"
            />
            {validation.cooldownError ? (
              <Text variant="caption" tone="warning">
                {validation.cooldownError}
              </Text>
            ) : null}
          </View>
        </Section>

        <Section
          title={`Members (${draft.members.length})`}
          footer="Use the arrows to set failover priority. Opt-in members are used only when pinned or every primary member is in cooldown."
        >
          {draft.members.length === 0 ? (
            <View key="empty" style={{ padding: spacing.lg }}>
              <Text tone="secondary">No members added yet. Add a compatible provider below.</Text>
            </View>
          ) : (
            draft.members.map((member, idx) => {
              const limited = formatLimitedUntil(member.limitedUntil);
              const detailParts = [
                `#${idx + 1}`,
                deviceLabel(member.device),
                !member.enabled ? "Disabled" : member.optIn ? "Opt-in" : "Primary",
                limited,
              ].filter(Boolean);
              return (
                <View key={`${member.device}:${member.instanceId}`} style={{ padding: spacing.md, gap: spacing.sm }}>
                  <View style={[styles.rowBetween, { gap: spacing.sm }]}>
                    <View style={[styles.rowCenter, { gap: spacing.sm, flex: 1 }]}>
                      <ProviderBadge instance={member} size={28} />
                      <View style={{ flex: 1, gap: 2 }}>
                        <Text weight="600" numberOfLines={1} tone={member.enabled ? "primary" : "secondary"}>
                          {member.label}
                        </Text>
                        <Text variant="caption" tone={limited ? "danger" : "secondary"} numberOfLines={1}>
                          {detailParts.join(" · ")}
                        </Text>
                      </View>
                    </View>
                    <View style={[styles.rowCenter, { gap: 2 }]}>
                      <Pressable
                        onPress={() => {
                          inBackground(Haptics.selectionAsync(), "PoolEditor: moveMemberUp");
                          updateDraft((d) => ({ ...d, members: moveMember(d.members, idx, "up") }));
                        }}
                        disabled={idx === 0 || saving}
                        accessibilityRole="button"
                        accessibilityLabel={`Move ${member.label} up`}
                        style={({ pressed }) => [styles.iconBtn, { opacity: idx === 0 ? 0.3 : pressed ? 0.6 : 1 }]}
                      >
                        <Icon name="arrow-up" size={18} color={colors.textSecondary} />
                      </Pressable>
                      <Pressable
                        onPress={() => {
                          inBackground(Haptics.selectionAsync(), "PoolEditor: moveMemberDown");
                          updateDraft((d) => ({ ...d, members: moveMember(d.members, idx, "down") }));
                        }}
                        disabled={idx === draft.members.length - 1 || saving}
                        accessibilityRole="button"
                        accessibilityLabel={`Move ${member.label} down`}
                        style={({ pressed }) => [styles.iconBtn, { opacity: idx === draft.members.length - 1 ? 0.3 : pressed ? 0.6 : 1 }]}
                      >
                        <Icon name="arrow-down" size={18} color={colors.textSecondary} />
                      </Pressable>
                      <Pressable
                        onPress={() => {
                          inBackground(Haptics.selectionAsync(), "PoolEditor: removeMember");
                          updateDraft((d) => ({
                            ...d,
                            members: d.members
                              .filter((m) => !(m.device === member.device && m.instanceId === member.instanceId))
                              .map((m, order) => ({ ...m, order })),
                          }));
                        }}
                        disabled={saving}
                        accessibilityRole="button"
                        accessibilityLabel={`Remove ${member.label} from pool`}
                        style={({ pressed }) => [styles.iconBtn, { opacity: pressed ? 0.6 : 1 }]}
                      >
                        <Icon name="remove-circle-outline" size={18} color={colors.danger} />
                      </Pressable>
                    </View>
                  </View>

                  <View style={[styles.rowCenter, { gap: spacing.xs, flexWrap: "wrap" }]}>
                    <Pressable
                      onPress={() => {
                        inBackground(Haptics.selectionAsync(), "PoolEditor: toggleMemberOptIn");
                        updateDraft((d) => ({
                          ...d,
                          members: d.members.map((m, i) => (i === idx ? { ...m, optIn: !m.optIn } : m)),
                        }));
                      }}
                      disabled={saving}
                      accessibilityRole="switch"
                      accessibilityState={{ checked: member.optIn }}
                      accessibilityLabel={`${member.label} opt-in only`}
                      style={({ pressed }) => [
                        styles.memberToggleChip,
                        {
                          borderRadius: radius.sm,
                          borderColor: member.optIn ? colors.accent : colors.border,
                          backgroundColor: member.optIn ? `${colors.accent}16` : colors.surfaceRaised,
                          opacity: pressed ? 0.7 : 1,
                        },
                      ]}
                    >
                      <Text variant="caption" weight="600" tone={member.optIn ? "accent" : "secondary"}>
                        {member.optIn ? "Opt-in only" : "Auto-failover"}
                      </Text>
                    </Pressable>
                    <Pressable
                      onPress={() => {
                        inBackground(Haptics.selectionAsync(), "PoolEditor: toggleMemberEnabled");
                        updateDraft((d) => ({
                          ...d,
                          members: d.members.map((m, i) => (i === idx ? { ...m, enabled: !m.enabled } : m)),
                        }));
                      }}
                      disabled={saving}
                      accessibilityRole="switch"
                      accessibilityState={{ checked: member.enabled }}
                      accessibilityLabel={`${member.label} enabled in pool`}
                      style={({ pressed }) => [
                        styles.memberToggleChip,
                        {
                          borderRadius: radius.sm,
                          borderColor: member.enabled ? colors.border : colors.warning,
                          backgroundColor: colors.surfaceRaised,
                          opacity: pressed ? 0.7 : 1,
                        },
                      ]}
                    >
                      <Text variant="caption" weight="600" tone={member.enabled ? "primary" : "warning"}>
                        {member.enabled ? "Enabled" : "Disabled"}
                      </Text>
                    </Pressable>
                    {limited ? <Chip label={limited} tone="danger" /> : null}
                  </View>
                </View>
              );
            })
          )}
        </Section>

        <Section title="Add compatible member">
          {compatible.length === 0 ? (
            <View key="no-compatible" style={{ padding: spacing.lg }}>
              <Text variant="footnote" tone="secondary">
                No other compatible instances match this continuation family and device scope.
              </Text>
            </View>
          ) : (
            compatible.map((instance, idx) => (
              <Pressable
                key={`${instance.device}:${instance.id}`}
                onPress={() => {
                  inBackground(Haptics.selectionAsync(), "PoolEditor: addMember");
                  updateDraft((d) => ({
                    ...d,
                    members: [...d.members, draftMemberFromInstance(instance, d.members.length)],
                  }));
                }}
                disabled={saving}
                accessibilityRole="button"
                accessibilityLabel={`Add ${instance.label} to pool`}
                style={({ pressed }) => [
                  styles.rowBetween,
                  {
                    paddingHorizontal: spacing.lg,
                    paddingVertical: spacing.md,
                    minHeight: minTap,
                    borderTopWidth: idx > 0 ? StyleSheet.hairlineWidth : 0,
                    borderTopColor: colors.border,
                    backgroundColor: pressed ? colors.controlFill : colors.surface,
                  },
                ]}
              >
                <View style={[styles.rowCenter, { gap: spacing.md, flex: 1 }]}>
                  <ProviderBadge instance={instance} size={24} />
                  <View style={{ flex: 1, gap: 2 }}>
                    <Text numberOfLines={1}>{instance.label}</Text>
                    <Text variant="footnote" tone="secondary" numberOfLines={1}>
                      {deviceLabel(instance.device)}
                    </Text>
                  </View>
                </View>
                <Icon name="add-circle-outline" size={20} color={colors.accent} />
              </Pressable>
            ))
          )}
        </Section>

        {validation.memberError ? (
          <Text variant="footnote" tone="danger" style={{ paddingHorizontal: spacing.xs }}>
            {validation.memberError}
          </Text>
        ) : null}

        {saveError ? (
          <Text variant="footnote" tone="danger" style={{ paddingHorizontal: spacing.xs }} accessibilityLiveRegion="polite">
            {saveError}
          </Text>
        ) : null}

        <View style={{ gap: spacing.sm }}>
          <Button
            label={isEditing ? "Save pool" : "Create pool"}
            loading={saving}
            disabled={!validation.valid || saving}
            block
            onPress={save}
          />
          {isEditing ? (
            <Section>
              <ListRow key="delete" icon="trash-outline" title="Delete pool" destructive opens={false} onPress={confirmDelete} />
            </Section>
          ) : null}
        </View>
      </View>
    </Screen>
  );
}

const styles = StyleSheet.create({
  rowBetween: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  rowCenter: { flexDirection: "row", alignItems: "center" },
  iconBtn: { minHeight: minTap - 6, minWidth: 34, alignItems: "center", justifyContent: "center" },
  memberToggleChip: {
    paddingHorizontal: 10,
    paddingVertical: 5,
    borderWidth: StyleSheet.hairlineWidth,
  },
});
