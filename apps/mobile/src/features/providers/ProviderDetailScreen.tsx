import { useState } from "react";
import { Alert, Pressable, StyleSheet, View } from "react-native";
import type { ProviderInstance, ProviderPatch } from "@/api";
import { formatLimitedUntil, isProviderLimited } from "@/features/ember/runtime";
import { inBackground } from "@/log";
import type { RootScreenProps } from "@/navigation/types";
import { useAcpRegistry, useFailoverHistory, usePatchProvider, usePools, useProviders, useRemoveProvider } from "@/state/queries";
import { useTheme } from "@/theme";
import { Button, EmptyState, ErrorState, Icon, ListRow, Loading, Screen, Section, Text, TextField, Toggle, usePullRefresh } from "@/ui";
import { FailoverTimeline } from "./FailoverTimeline";
import { accentSwatches, badgeInk, sameAccent } from "./badge";
import { instanceById } from "./catalog";
import { editable, rowsOf, secretLine, textOf, visibleFields } from "./form";
import { authLook, checkedLine, deviceLabel, driverLabel, failoverPlace, ordinal, readError, refusedLine, validLabel } from "./list";
import { continuationFamilyOf, poolSummaryLine, poolsForInstance } from "./pools";
import { ProviderBadge } from "./ProviderBadge";
import { cleanVersion, distributionLabel, registryAgentFromInstance, sandboxLabel } from "./registry";
import { RegistryTrustSheet } from "./RegistryTrustSheet";
import { useNow } from "./useNow";

/**
 * One provider instance: its badge and name, which can be changed (label, accent), its switch, and what it is: id,
 * driver, device, where its record is kept, its groups and place in the failover order, and its health.
 */
export function ProviderDetailScreen({ navigation, route }: RootScreenProps<"ProviderDetail">) {
  const { spacing } = useTheme();
  const { device, id } = route.params;
  const providers = useProviders();
  const pools = usePools();
  const failover = useFailoverHistory({ instance: id, limit: 5 });
  const patch = usePatchProvider();
  const remove = useRemoveProvider();
  const pull = usePullRefresh(() => Promise.all([providers.refetch(), pools.refetch(), failover.refetch()]));
  const now = useNow();
  const [draft, setDraft] = useState<string | null>(null);
  const [refused, setRefused] = useState<string | null>(null);
  const [updateOpen, setUpdateOpen] = useState(false);

  const page = providers.data;
  const lookedUp = page ? instanceById(page, id, device) : undefined;
  const reg = lookedUp && lookedUp.device === device ? (lookedUp.registry ?? null) : null;
  const registryLookup = useAcpRegistry({ q: reg?.agentId, device: lookedUp?.device }, Boolean(reg && updateOpen));

  if (providers.isPending) return <Loading />;
  if (providers.isError)
    return <ErrorState message={readError(providers.error)} onRetry={() => inBackground(providers.refetch(), "Provider: refetch")} />;
  const instance = lookedUp;
  if (!instance || instance.device !== device || !page)
    return <EmptyState title="Not listed any more" message="Its device may be asleep, or it was taken off. Pull to check again." />;

  const send = (change: ProviderPatch, after?: () => void) => {
    setRefused(null);
    patch.mutate(
      { device, id, patch: change },
      { onSuccess: () => after?.(), onError: (error) => setRefused(refusedLine(instance, change, error.message)) },
    );
  };
  const label = draft ?? instance.label;
  const typed = validLabel(label);
  const changed = typed !== null && typed !== instance.label;
  const place = failoverPlace(page, instance);
  const auth = authLook(instance);
  const health = instance.health;
  const canEdit = editable(instance);
  const descriptor = page.descriptors.find((d) => d.driver === instance.driver);
  const shownFields = descriptor ? visibleFields(descriptor, instance.config ?? {}) : [];
  const confirmRemove = () =>
    Alert.alert(
      `Remove ${instance.label}?`,
      `It comes off ${deviceLabel(instance.device)}, with the secrets stored for it. Nothing is picked or fails over to it after.`,
      [
        { text: "Cancel", style: "cancel" },
        {
          text: "Remove",
          style: "destructive",
          onPress: () => remove.mutate({ device, id }, { onSuccess: () => navigation.goBack() }),
        },
      ],
    );
  return (
    <Screen scroll {...pull}>
      <View style={{ gap: spacing.lg }}>
        <View style={[styles.line, { gap: spacing.md, paddingHorizontal: spacing.xs }]}>
          <ProviderBadge instance={instance} size={44} />
          <View style={styles.grow}>
            <Text variant="headline" numberOfLines={2}>
              {instance.label}
            </Text>
            <Text variant="footnote" tone="secondary">
              {`${driverLabel(page, instance.driver)} · ${deviceLabel(instance.device)}`}
            </Text>
          </View>
        </View>

        <Section title="Identity" footer="The label and colour never change its id: sessions and settings keep naming it the same.">
          <View key="label" style={{ padding: spacing.md, gap: spacing.sm }}>
            <Text variant="footnote" tone="secondary">
              Label
            </Text>
            <TextField
              value={label}
              onChangeText={setDraft}
              maxLength={60}
              autoCorrect={false}
              returnKeyType="done"
              accessibilityLabel="Label"
              onSubmitEditing={() => (changed ? send({ label: typed }, () => setDraft(null)) : undefined)}
            />
            {draft !== null && typed === null ? (
              <Text variant="footnote" tone="warning">
                A label is 1 to 60 characters.
              </Text>
            ) : null}
            {changed ? (
              <View style={[styles.line, { gap: spacing.sm }]}>
                <Button label="Save label" loading={patch.isPending} onPress={() => send({ label: typed }, () => setDraft(null))} />
                <Button label="Cancel" variant="plain" onPress={() => setDraft(null)} />
              </View>
            ) : null}
          </View>
          <View key="accent" style={{ padding: spacing.md, gap: spacing.sm }}>
            <Text variant="footnote" tone="secondary">
              Accent colour
            </Text>
            <Swatches instance={instance} onPick={(accent) => send({ accent })} />
          </View>
          <ListRow
            key="enabled"
            title="May be picked"
            subtitle={instance.enabled ? "On: sessions and failover can use it" : "Off: listed, never picked"}
            trailing={<Toggle value={instance.enabled} onChange={(on) => send({ enabled: on })} label="May be picked" />}
          />
        </Section>

        {refused ? (
          <Text variant="footnote" tone="danger" style={{ paddingHorizontal: spacing.xs }} accessibilityLiveRegion="polite">
            {refused}
          </Text>
        ) : null}

        {shownFields.length + (instance.env ?? []).length > 0 ? (
          <Section
            title="Configuration"
            footer={
              canEdit
                ? "Secrets are stored on the device only: only whether one is set shows here."
                : "The server keeps this one: it is read-only here."
            }
          >
            {[
              ...shownFields.map((f) => (
                <Fact
                  key={`field-${f.key}`}
                  label={f.title}
                  value={
                    f.control === "secret"
                      ? secretLine(instance.secrets?.[f.key] ?? undefined)
                      : f.control === "args" || f.control === "list"
                        ? rowsOf(instance.config?.[f.key]).join(" ") || "None"
                        : textOf(instance.config?.[f.key]) || "Not set"
                  }
                />
              )),
              ...(instance.env ?? []).map((e) => (
                <Fact key={`env-${e.name}`} label={e.name} value={e.sensitive ? secretLine(e.secret ?? undefined) : (e.value ?? "")} />
              )),
            ]}
          </Section>
        ) : null}

        {canEdit ? (
          <Section key="actions">
            <ListRow
              key="edit"
              icon="create-outline"
              title="Edit configuration"
              subtitle="Its label, colour, fields, secrets and environment"
              onPress={() => navigation.navigate("EditProvider", { device, id, label: instance.label })}
            />
            <ListRow key="remove" icon="trash-outline" title="Remove provider" destructive opens={false} onPress={confirmRemove} />
          </Section>
        ) : null}
        {remove.isError ? (
          <Text variant="footnote" tone="danger" style={{ paddingHorizontal: spacing.xs }} accessibilityLiveRegion="polite">
            {`Not removed: ${remove.error.message}`}
          </Text>
        ) : null}

        <Section title="What it is">
          <Fact key="id" label="Id" value={instance.id} />
          <Fact key="driver" label="Driver" value={`${driverLabel(page, instance.driver)} (${instance.driver})`} />
          <Fact key="family" label="Continuation family" value={continuationFamilyOf(instance)} />
          <Fact key="device" label="Device" value={deviceLabel(instance.device)} />
          {instance.optIn ? <Fact key="optIn" label="Pool scheduling" value="Opt-in only" /> : null}
          <Fact
            key="source"
            label="Kept in"
            value={instance.source === "server" ? "The server's accounts" : "The runner's providers file"}
          />
          <Fact
            key="groups"
            label="Groups"
            value={
              (instance.groups ?? []).length === 0
                ? "Any work"
                : `${(instance.groups ?? []).join(", ")}${instance.groupsOnly ? " · only their work" : ""}`
            }
          />
          <Fact
            key="order"
            label="Failover order"
            value={place !== undefined ? `${ordinal(place)} on ${deviceLabel(instance.device)}` : "After the numbered ones"}
          />
        </Section>

        <Section title="Health" footer={checkedLine(health.checkedAt ? Date.parse(health.checkedAt) : undefined, now)}>
          <Fact key="installed" label="Installed" value={health.installed ? "Yes" : "No"} />
          <Fact key="version" label="Version" value={health.version ?? "Not known"} />
          <Fact key="login" label="Login" value={auth.label} />
          {isProviderLimited(instance.limitedUntil) ? (
            <Fact
              key="cooldown"
              label="Cooldown"
              value={[formatLimitedUntil(instance.limitedUntil), instance.limitedWhy].filter(Boolean).join(" · ") || "Limited"}
              danger
            />
          ) : null}
          {instance.driver === "claude" && (instance.used5h != null || instance.used7d != null) ? (
            <Fact
              key="quota"
              label="Quota"
              value={[
                instance.used5h != null ? `5h ${Math.round(instance.used5h)}%` : null,
                instance.used7d != null ? `7d ${Math.round(instance.used7d)}%` : null,
              ]
                .filter(Boolean)
                .join(" · ")}
            />
          ) : null}
          {health.error ? <Fact key="error" label="Last error" value={health.error} danger /> : null}
        </Section>

        <Section title="Failover pools">
          {poolsForInstance(pools.data?.pools, instance).map(({ pool, place: rank }) => (
            <ListRow
              key={pool.id}
              title={pool.label}
              subtitle={`#${rank} in pool · ${poolSummaryLine(pool)}`}
              onPress={() => navigation.navigate("PoolEditor", { id: pool.id })}
            />
          ))}
          <ListRow
            key="create-pool"
            icon="add-circle-outline"
            title="Create failover pool"
            subtitle="Group compatible instances together"
            onPress={() => navigation.navigate("PoolEditor", { seedInstanceId: instance.id, seedDevice: instance.device })}
          />
        </Section>

        <Section title="Failover history">
          {(failover.data?.events ?? []).length > 0 ? (
            <View key="events" style={{ padding: spacing.md }}>
              <FailoverTimeline
                events={(failover.data?.events ?? []).slice(0, 3)}
                pools={pools.data?.pools}
                instances={page.instances}
                compact
                onPressEvent={(event) => {
                  if (event.poolId) navigation.navigate("PoolEditor", { id: event.poolId });
                }}
              />
            </View>
          ) : (
            <View key="no-events" style={{ padding: spacing.lg }}>
              <Text variant="footnote" tone="secondary">
                No failovers for this provider yet.
              </Text>
            </View>
          )}
          <ListRow
            key="view-history"
            icon="time-outline"
            title="View failover history"
            onPress={() => navigation.navigate("FailoverHistory", { instance: instance.id })}
          />
        </Section>

        {reg ? (
          <Section title="Registry">
            <Fact key="reg-agent" label="Agent ID" value={reg.agentId} />
            <Fact key="reg-version" label="Pinned version" value={`v${cleanVersion(reg.installedVersion)}`} />
            <Fact key="reg-distribution" label="Distribution" value={distributionLabel(reg.distribution)} />
            <Fact
              key="reg-sha256"
              label="SHA-256"
              value={
                reg.sha256
                  ? `Verified (${reg.sha256.slice(0, 12)}\u2026)`
                  : reg.distribution === "binary"
                    ? "Unverified"
                    : `Package (${reg.distribution})`
              }
            />
            <Fact key="reg-sandbox" label="Sandbox" value={sandboxLabel(reg.sandbox ?? "auto")} />
            {reg.updateAvailable ? (
              <View key="reg-update" style={{ padding: spacing.md }}>
                <Button
                  label={reg.latestVersion ? `Update to v${cleanVersion(reg.latestVersion)}` : "Update available"}
                  icon="download-outline"
                  block
                  onPress={() => setUpdateOpen(true)}
                />
              </View>
            ) : null}
          </Section>
        ) : null}
      </View>
      {reg ? (
        <RegistryTrustSheet
          visible={updateOpen}
          mode="update"
          device={instance.device}
          agent={registryLookup.data?.agents.find((a) => a.id === reg.agentId) ?? registryAgentFromInstance(instance, reg)}
          instance={instance}
          sandboxAvailable={registryLookup.data?.sandboxAvailable ?? null}
          loadingAgent={registryLookup.isLoading && !registryLookup.isError}
          onClose={() => setUpdateOpen(false)}
          onDone={() => setUpdateOpen(false)}
        />
      ) : null}
    </Screen>
  );
}

/** A label and its value, side by side. */
function Fact({ label, value, danger = false }: { label: string; value: string; danger?: boolean }) {
  const { spacing } = useTheme();
  return (
    <View
      accessible
      accessibilityLabel={`${label}: ${value}`}
      style={[styles.line, { gap: spacing.md, paddingHorizontal: spacing.lg, paddingVertical: spacing.md }]}
    >
      <Text tone="secondary">{label}</Text>
      <Text tone={danger ? "danger" : "primary"} style={[styles.grow, { textAlign: "right" }]} selectable>
        {value}
      </Text>
    </View>
  );
}

/** None, then each accent; the one in use ringed. `""` clears it. */
function Swatches({ instance, onPick }: { instance: ProviderInstance; onPick: (accent: string) => void }) {
  const { colors, spacing } = useTheme();
  const size = 34;
  const none = !instance.accent;
  return (
    <View style={[styles.line, { gap: spacing.sm, flexWrap: "wrap" }]} accessibilityRole="radiogroup" accessibilityLabel="Accent colour">
      <Pressable
        onPress={() => (none ? undefined : onPick(""))}
        accessibilityRole="radio"
        accessibilityState={{ checked: none }}
        accessibilityLabel="No colour"
        style={[
          styles.swatch,
          {
            width: size,
            height: size,
            borderRadius: size / 2,
            backgroundColor: colors.surfaceRaised,
            borderColor: none ? colors.accent : colors.border,
            borderWidth: none ? 2 : 1,
          },
        ]}
      >
        <Icon name="close" size={14} color={colors.textSecondary} />
      </Pressable>
      {accentSwatches.map((hex) => {
        const on = sameAccent(instance.accent, hex);
        return (
          <Pressable
            key={hex}
            onPress={() => (on ? undefined : onPick(hex))}
            accessibilityRole="radio"
            accessibilityState={{ checked: on }}
            accessibilityLabel={`Colour ${hex}`}
            style={[
              styles.swatch,
              {
                width: size,
                height: size,
                borderRadius: size / 2,
                backgroundColor: hex,
                borderColor: on ? colors.accent : "transparent",
                borderWidth: 2,
              },
            ]}
          >
            {on ? <Icon name="checkmark" size={16} color={badgeInk(hex)} /> : null}
          </Pressable>
        );
      })}
    </View>
  );
}

const styles = StyleSheet.create({
  line: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1 },
  swatch: { alignItems: "center", justifyContent: "center" },
});
