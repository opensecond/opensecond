import { useState, type ReactNode } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import type { AgentBrainView, PickerInstance } from "@/api";
import { BrandLogo } from "@/features/apps/logos/AppLogoTile";
import { useAgentBrain, usePicker, useUpdateAgentBrain } from "@/state/queries";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import { IconTile, SettingsCard, SettingsSwitch, sandFill } from "@/ui/SettingsCard";
import { ROLE_COPY, buildRoleBrainWrite, parseRoleSelection, type AgentModelRole } from "./agentModels";
import { friendlyAiSummary } from "./friendly";
import { RoleModelPickerSheet } from "./RoleModelPickerSheet";

export interface AgentModelsSectionViewProps {
  brain: AgentBrainView | null;
  instances: readonly PickerInstance[];
  busy?: boolean;
  error?: string | null;
  showHeading?: boolean;
  onOpenRole: (role: AgentModelRole) => void;
  onToggleLowEffort: (value: boolean) => void;
  onToggleStrictProvider: (value: boolean) => void;
}

/**
 * Pure warm `MODELS` grouped card showing an agent's two model roles (`Chat & Orchestration`, `Threads & Deep Work`),
 * `Fast background checks` (low thinking on quiet watch/event checks), and `Stay on selected provider` lock.
 */
export function AgentModelsSectionView({
  brain,
  instances,
  busy = false,
  error,
  showHeading = true,
  onOpenRole,
  onToggleLowEffort,
  onToggleStrictProvider,
}: AgentModelsSectionViewProps) {
  const { colors, scheme, warm } = useTheme();
  const primary = parseRoleSelection(brain?.primary, brain?.options, instances);
  const work = parseRoleSelection(brain?.work, brain?.workOptions, instances);
  const lowEffortEvents = brain?.lowEffortEvents === true;
  const strictProvider = brain?.strictProvider === true;
  const tileBg = sandFill(scheme, colors);

  return (
    <View testID="agent-models-section" style={styles.section}>
      {showHeading ? (
        <Text accessibilityRole="header" style={[styles.heading, { color: colors.textSecondary }]}>
          MODELS
        </Text>
      ) : null}

      {brain === null ? (
        <SettingsCard>
          <View style={styles.unavailableRow}>
            <Text style={[styles.title, { color: colors.text }]}>Model roles unavailable</Text>
            <Text style={[styles.subtitle, { color: colors.textSecondary }]}>Update your server to configure per-agent model roles.</Text>
          </View>
        </SettingsCard>
      ) : (
        <SettingsCard inset={62}>
          <RoleRow
            testID="agent-role-primary"
            title={ROLE_COPY.primary.title}
            subtitle={ROLE_COPY.primary.subtitle}
            value={primary.summary}
            brand={primary.brand}
            tileBg={tileBg}
            edgeColor={warm.glassEdge}
            onPress={() => onOpenRole("primary")}
          />

          <View testID="agent-low-effort-row" style={styles.toggleRow}>
            <IconTile icon="flash-outline" size={36} />
            <View style={styles.copy}>
              <Text numberOfLines={1} style={[styles.title, { color: colors.text }]}>
                Fast background checks
              </Text>
              <Text numberOfLines={2} style={[styles.subtitle, { color: colors.textSecondary }]}>
                Use Low thinking on quiet watch & event checks
              </Text>
            </View>
            <SettingsSwitch
              testID="agent-low-effort-switch"
              value={lowEffortEvents}
              disabled={busy}
              label="Fast background checks"
              onChange={onToggleLowEffort}
            />
          </View>

          <RoleRow
            testID="agent-role-work"
            title={ROLE_COPY.work.title}
            subtitle={ROLE_COPY.work.subtitle}
            value={work.summary}
            brand={work.brand ?? primary.brand}
            tileBg={tileBg}
            edgeColor={warm.glassEdge}
            onPress={() => onOpenRole("work")}
          />

          <View testID="agent-strict-provider-row" style={styles.toggleRow}>
            <IconTile icon="lock-closed-outline" size={36} />
            <View style={styles.copy}>
              <Text numberOfLines={1} style={[styles.title, { color: colors.text }]}>
                Stay on selected provider
              </Text>
              <Text numberOfLines={2} style={[styles.subtitle, { color: colors.textSecondary }]}>
                Never fall back to another AI provider
              </Text>
            </View>
            <SettingsSwitch
              testID="agent-strict-provider-switch"
              value={strictProvider}
              disabled={busy}
              label="Stay on selected provider"
              onChange={onToggleStrictProvider}
            />
          </View>
        </SettingsCard>
      )}

      {error ? (
        <Text testID="agent-models-error" variant="footnote" tone="danger" style={styles.error}>
          {error}
        </Text>
      ) : null}
    </View>
  );
}

function RoleRow({
  testID,
  title,
  subtitle,
  value,
  brand,
  tileBg,
  edgeColor,
  onPress,
}: {
  testID: string;
  title: string;
  subtitle: string;
  value: string;
  brand: ReturnType<typeof parseRoleSelection>["brand"];
  tileBg: string;
  edgeColor: string;
  onPress: () => void;
}) {
  const { colors } = useTheme();
  return (
    <Pressable
      testID={testID}
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={`${title}, ${value}. ${subtitle}`}
      style={({ pressed }) => [styles.roleRow, { backgroundColor: pressed ? colors.surfaceL3 : "transparent" }]}
    >
      <View style={[styles.brandTile, { backgroundColor: tileBg, borderColor: edgeColor }]}>
        {brand ? (
          <BrandLogo brand={brand} size={20} ink={colors.text} />
        ) : (
          <Icon name="hardware-chip-outline" size={19} color={colors.text} />
        )}
      </View>

      <View style={styles.copy}>
        <Text numberOfLines={1} style={[styles.title, { color: colors.text }]}>
          {title}
        </Text>
        <Text numberOfLines={2} style={[styles.subtitle, { color: colors.textSecondary }]}>
          {subtitle}
        </Text>
        <View style={styles.valueRow}>
          <View style={[styles.valuePill, { backgroundColor: colors.surfaceL3, borderColor: edgeColor }]}>
            <Text numberOfLines={1} style={[styles.valueText, { color: colors.text }]}>
              {value}
            </Text>
          </View>
        </View>
      </View>

      <Icon name="chevron-forward" size={17} color={colors.textTertiary} />
    </Pressable>
  );
}

export interface AgentAdvancedAiDisclosureProps {
  brain: AgentBrainView | null;
  instances: readonly PickerInstance[];
  defaultExpanded?: boolean;
  expanded?: boolean;
  onToggle?: () => void;
  busy?: boolean;
  error?: string | null;
  onOpenRole: (role: AgentModelRole) => void;
  onToggleLowEffort: (value: boolean) => void;
  onToggleStrictProvider: (value: boolean) => void;
  advancedExtras?: ReactNode;
}

/** Collapsible "AI & Speed (Advanced)" row that tucks per-slot model and technical settings out of the main view. */
export function AgentAdvancedAiDisclosure({
  brain,
  instances,
  defaultExpanded = false,
  expanded: controlledExpanded,
  onToggle,
  busy = false,
  error,
  onOpenRole,
  onToggleLowEffort,
  onToggleStrictProvider,
  advancedExtras,
}: AgentAdvancedAiDisclosureProps) {
  const { colors, warm } = useTheme();
  const [innerExpanded, setInnerExpanded] = useState(defaultExpanded);
  const expanded = controlledExpanded ?? innerExpanded;
  const summary = friendlyAiSummary(brain, instances);

  const handleToggle = () => {
    if (onToggle) onToggle();
    else setInnerExpanded((prev) => !prev);
  };

  return (
    <View testID="agent-advanced-ai-section" style={styles.section}>
      <SettingsCard>
        <Pressable
          testID="agent-advanced-ai-toggle"
          onPress={handleToggle}
          accessibilityRole="button"
          accessibilityState={{ expanded }}
          accessibilityLabel={`AI & Speed (Advanced), ${summary}`}
          style={({ pressed }) => [styles.toggleRow, { backgroundColor: pressed ? colors.surfaceL3 : "transparent" }]}
        >
          <IconTile icon="hardware-chip-outline" size={36} />
          <View style={styles.copy}>
            <Text numberOfLines={1} style={[styles.title, { color: colors.text }]}>
              AI & Speed (Advanced)
            </Text>
            <Text numberOfLines={2} style={[styles.subtitle, { color: colors.textSecondary }]}>
              Models, thinking speed & technical details
            </Text>
          </View>
          <View
            testID="agent-advanced-ai-summary"
            style={[styles.summaryPill, { backgroundColor: colors.surfaceL3, borderColor: warm.glassEdge }]}
          >
            <Text numberOfLines={1} style={[styles.valueText, { color: colors.text }]}>
              {summary}
            </Text>
          </View>
          <Icon name={expanded ? "chevron-up" : "chevron-down"} size={17} color={colors.textTertiary} />
        </Pressable>
      </SettingsCard>

      {expanded ? (
        <View testID="agent-advanced-ai-body" style={styles.expandedBody}>
          <AgentModelsSectionView
            brain={brain}
            instances={instances}
            busy={busy}
            error={error}
            showHeading={false}
            onOpenRole={onOpenRole}
            onToggleLowEffort={onToggleLowEffort}
            onToggleStrictProvider={onToggleStrictProvider}
          />
          {advancedExtras}
        </View>
      ) : null}
    </View>
  );
}

/** Wired model settings backed by `GET / PUT /api/agents/{id}/brain` and the room's picker catalog. */
export function AgentModelsSection({
  agentId,
  room,
  enabled = true,
  collapsible = false,
  advancedExtras,
}: {
  agentId: string;
  room: number;
  enabled?: boolean;
  collapsible?: boolean;
  advancedExtras?: ReactNode;
}) {
  const brainQuery = useAgentBrain(agentId, enabled);
  const pickerQuery = usePicker(room, enabled);
  const updateBrain = useUpdateAgentBrain(agentId);
  const [pickingRole, setPickingRole] = useState<AgentModelRole | null>(null);

  if (brainQuery.isPending && !collapsible) return null;
  const brain = brainQuery.isPending || brainQuery.isError ? null : (brainQuery.data ?? null);
  const instances = pickerQuery.data?.instances ?? [];
  const primary = parseRoleSelection(brain?.primary, brain?.options, instances);
  const work = parseRoleSelection(brain?.work, brain?.workOptions, instances);
  const activeRole = pickingRole ?? "primary";
  const activeSummary = activeRole === "primary" ? primary : work;
  const activeDriver = activeRole === "primary" ? brain?.primary?.driver : brain?.work?.driver;

  const onToggleLowEffort = (value: boolean) => {
    if (!brain) return;
    updateBrain.mutate({
      primary: brain.primary ?? null,
      policyId: brain.policyId ?? null,
      options: brain.options ?? {},
      lowEffortEvents: value,
      mode: brain.mode ?? null,
    });
  };
  const onToggleStrictProvider = (value: boolean) => {
    if (!brain) return;
    updateBrain.mutate({
      primary: brain.primary ?? null,
      policyId: brain.policyId ?? null,
      options: brain.options ?? {},
      strictProvider: value,
      mode: brain.mode ?? null,
    });
  };

  return (
    <>
      {collapsible ? (
        <AgentAdvancedAiDisclosure
          brain={brain}
          instances={instances}
          busy={updateBrain.isPending}
          error={updateBrain.error?.message ?? null}
          onOpenRole={(role) => setPickingRole(role)}
          onToggleLowEffort={onToggleLowEffort}
          onToggleStrictProvider={onToggleStrictProvider}
          advancedExtras={advancedExtras}
        />
      ) : (
        <AgentModelsSectionView
          brain={brain}
          instances={instances}
          busy={updateBrain.isPending}
          error={updateBrain.error?.message ?? null}
          onOpenRole={(role) => setPickingRole(role)}
          onToggleLowEffort={onToggleLowEffort}
          onToggleStrictProvider={onToggleStrictProvider}
        />
      )}

      {brain ? (
        <RoleModelPickerSheet
          visible={pickingRole !== null}
          role={activeRole}
          instances={instances}
          selectedModelId={activeSummary.baseModelId}
          selectedDriver={activeDriver}
          selectedThinkingLevel={activeSummary.thinkingLevel}
          busy={updateBrain.isPending}
          onClose={() => setPickingRole(null)}
          onPick={(picked) => {
            updateBrain.mutate(buildRoleBrainWrite(brain, activeRole, picked));
          }}
          onClearWork={
            activeRole === "work"
              ? () => {
                  updateBrain.mutate(
                    {
                      primary: brain.primary ?? null,
                      policyId: brain.policyId ?? null,
                      options: brain.options ?? {},
                      work: null,
                      mode: brain.mode ?? null,
                    },
                    { onSuccess: () => setPickingRole(null) },
                  );
                }
              : undefined
          }
        />
      ) : null}
    </>
  );
}

const styles = StyleSheet.create({
  section: { gap: 8 },
  heading: {
    fontSize: 12,
    lineHeight: 16,
    fontWeight: "600",
    letterSpacing: 0.7,
    paddingHorizontal: 6,
  },
  roleRow: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    paddingHorizontal: 14,
    paddingVertical: 13,
  },
  toggleRow: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    paddingHorizontal: 14,
    paddingVertical: 12,
  },
  brandTile: {
    width: 36,
    height: 36,
    borderRadius: 11,
    borderWidth: 1,
    alignItems: "center",
    justifyContent: "center",
  },
  copy: { flex: 1, minWidth: 0 },
  title: { fontSize: 15, lineHeight: 20, fontWeight: "600", letterSpacing: -0.25 },
  subtitle: { fontSize: 12.5, lineHeight: 17, marginTop: 2 },
  valueRow: { flexDirection: "row", marginTop: 7 },
  valuePill: {
    borderRadius: 999,
    borderWidth: 1,
    paddingHorizontal: 10,
    paddingVertical: 3.5,
    maxWidth: "100%",
  },
  valueText: { fontSize: 12.5, lineHeight: 16, fontWeight: "600", letterSpacing: -0.15 },
  summaryPill: {
    borderRadius: 999,
    borderWidth: 1,
    paddingHorizontal: 10,
    paddingVertical: 4,
    maxWidth: 124,
  },
  expandedBody: { gap: 12 },
  unavailableRow: { paddingHorizontal: 14, paddingVertical: 14, gap: 3 },
  error: { paddingHorizontal: 6 },
});
