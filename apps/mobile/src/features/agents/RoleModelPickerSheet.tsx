import * as Haptics from "expo-haptics";
import { Pressable, ScrollView, StyleSheet, View } from "react-native";
import type { PickerInstance } from "@/api";
import { BrandLogo } from "@/features/apps/logos/AppLogoTile";
import { inBackground } from "@/log";
import { minTap, useTheme } from "@/theme";
import { Icon, Sheet, Text } from "@/ui";
import { SettingsCard, sandFill } from "@/ui/SettingsCard";
import { ROLE_COPY, groupPickerEngines, type AgentModelRole, type EngineGroupModel } from "./agentModels";

export interface RoleModelPickerSheetProps {
  visible: boolean;
  role: AgentModelRole;
  instances: readonly PickerInstance[];
  selectedModelId: string | null;
  selectedDriver?: string | null;
  selectedThinkingLevel: string | null;
  busy?: boolean;
  onClose: () => void;
  onPick: (picked: { instance: PickerInstance; modelId: string; thinkingLevel: string | null }) => void;
  onClearWork?: () => void;
}

/**
 * Pure inner content of the role model picker sub-sheet: renders the 1-line role explanation, connected engine groups
 * with real brand SVG marks, active checkmark, and inline `Thinking` segmented pill bar underneath the selected model.
 */
export function RoleModelPickerContent({
  role,
  instances,
  selectedModelId,
  selectedDriver,
  selectedThinkingLevel,
  busy = false,
  onPick,
  onClearWork,
}: Omit<RoleModelPickerSheetProps, "visible" | "onClose">) {
  const { colors, scheme, warm } = useTheme();
  const groups = groupPickerEngines(instances);
  const copy = ROLE_COPY[role];

  return (
    <ScrollView contentContainerStyle={styles.scroll}>
      <Text testID="role-picker-subtitle" style={[styles.intro, { color: colors.textSecondary }]}>
        {copy.pickerSubtitle}
      </Text>

      {groups.length === 0 ? (
        <SettingsCard>
          <View style={styles.emptyRow}>
            <Text style={[styles.emptyTitle, { color: colors.text }]}>No connected models</Text>
            <Text style={[styles.emptySub, { color: colors.textSecondary }]}>Connect an AI provider to assign a model to this role.</Text>
          </View>
        </SettingsCard>
      ) : (
        groups.map((group) => (
          <View key={group.key} testID={`engine-group-${group.key}`} style={styles.group}>
            <View style={styles.groupHeader}>
              {group.brand ? (
                <View style={styles.brandWrap}>
                  <BrandLogo brand={group.brand} size={16} ink={colors.text} />
                </View>
              ) : (
                <Icon name="hardware-chip-outline" size={16} color={colors.textSecondary} />
              )}
              <Text style={[styles.groupName, { color: colors.text }]}>{group.label}</Text>
              {group.deviceSummary ? (
                <Text numberOfLines={1} style={[styles.groupDevices, { color: colors.textTertiary }]}>
                  {`· ${group.deviceSummary}`}
                </Text>
              ) : null}
            </View>

            <SettingsCard inset={16}>
              {group.models.map((entry) => {
                const isSelected =
                  selectedModelId === entry.model.id &&
                  (!selectedDriver || selectedDriver.toLowerCase() === entry.instance.driver.toLowerCase());
                const activeLevel = selectedThinkingLevel ?? entry.defaultThinking;
                return (
                  <ModelRow
                    key={entry.model.id}
                    entry={entry}
                    selected={isSelected}
                    activeLevel={activeLevel}
                    busy={busy}
                    trackBg={sandFill(scheme, colors)}
                    edgeColor={warm.glassEdge}
                    onSelect={() => {
                      inBackground(Haptics.selectionAsync(), "RoleModelPicker: select");
                      onPick({
                        instance: entry.instance,
                        modelId: entry.model.id,
                        thinkingLevel: isSelected ? activeLevel : entry.defaultThinking,
                      });
                    }}
                    onSelectLevel={(level) => {
                      inBackground(Haptics.selectionAsync(), "RoleModelPicker: level");
                      onPick({
                        instance: entry.instance,
                        modelId: entry.model.id,
                        thinkingLevel: level,
                      });
                    }}
                  />
                );
              })}
            </SettingsCard>
          </View>
        ))
      )}

      {role === "work" && onClearWork ? (
        <View style={styles.group}>
          <SettingsCard>
            <Pressable
              testID="role-picker-clear-work"
              disabled={busy}
              onPress={onClearWork}
              accessibilityRole="button"
              accessibilityLabel="Use Space worker policy"
              style={({ pressed }) => [styles.clearRow, { backgroundColor: pressed ? colors.surfaceL3 : "transparent" }]}
            >
              <View style={styles.clearText}>
                <Text style={[styles.modelTitle, { color: colors.text }]}>Use Space default</Text>
                <Text style={[styles.emptySub, { color: colors.textSecondary }]}>
                  Follow the Space worker policy instead of a fixed model
                </Text>
              </View>
              {selectedModelId === null ? <Icon name="checkmark" size={18} color={colors.text} /> : null}
            </Pressable>
          </SettingsCard>
        </View>
      ) : null}
    </ScrollView>
  );
}

function ModelRow({
  entry,
  selected,
  activeLevel,
  busy,
  trackBg,
  edgeColor,
  onSelect,
  onSelectLevel,
}: {
  entry: EngineGroupModel;
  selected: boolean;
  activeLevel: string | null;
  busy: boolean;
  trackBg: string;
  edgeColor: string;
  onSelect: () => void;
  onSelectLevel: (level: string) => void;
}) {
  const { colors } = useTheme();
  return (
    <View testID={`picker-model-${entry.model.id}`} style={[styles.modelBlock, selected && { backgroundColor: colors.surfaceL3 }]}>
      <Pressable
        disabled={busy}
        onPress={onSelect}
        accessibilityRole="button"
        accessibilityState={{ selected }}
        accessibilityLabel={entry.model.name}
        style={({ pressed }) => [styles.modelRow, pressed && { opacity: 0.72 }]}
      >
        <View style={styles.modelLabelWrap}>
          <Text numberOfLines={1} style={[styles.modelTitle, { color: colors.text, fontWeight: selected ? "600" : "500" }]}>
            {entry.model.name}
          </Text>
          {entry.model.isDefault && !selected ? <Text style={[styles.defaultHint, { color: colors.textTertiary }]}>Default</Text> : null}
        </View>
        {selected ? <Icon name="checkmark-circle" size={22} color={colors.brand} /> : null}
      </Pressable>

      {selected && entry.thinkingChoices.length > 0 ? (
        <View testID="thinking-pill-bar" style={styles.thinkingWrap}>
          <Text style={[styles.thinkingLabel, { color: colors.textSecondary }]}>Thinking</Text>
          <View
            accessibilityRole="radiogroup"
            accessibilityLabel="Thinking level"
            style={[styles.pillTrack, { backgroundColor: trackBg, borderColor: edgeColor }]}
          >
            {entry.thinkingChoices.map((choice) => {
              const active = choice.value === activeLevel;
              return (
                <Pressable
                  key={choice.value}
                  testID={`thinking-pill-${choice.value}`}
                  disabled={busy}
                  onPress={() => onSelectLevel(choice.value)}
                  accessibilityRole="radio"
                  accessibilityState={{ checked: active }}
                  accessibilityLabel={`${choice.label} thinking`}
                  style={[
                    styles.pill,
                    active && {
                      backgroundColor: colors.brand,
                    },
                  ]}
                >
                  <Text
                    numberOfLines={1}
                    style={[
                      styles.pillText,
                      {
                        color: active ? colors.onBrand : colors.textSecondary,
                        fontWeight: active ? "600" : "500",
                      },
                    ]}
                  >
                    {choice.label}
                  </Text>
                </Pressable>
              );
            })}
          </View>
        </View>
      ) : null}
    </View>
  );
}

/** Role Model Picker Sub-Sheet (`Chat & Orchestration` or `Threads & Deep Work`). */
export function RoleModelPickerSheet({ visible, onClose, ...rest }: RoleModelPickerSheetProps) {
  return (
    <Sheet visible={visible} title={ROLE_COPY[rest.role].title} onClose={onClose} right={{ label: "Done", strong: true, onPress: onClose }}>
      <RoleModelPickerContent {...rest} />
    </Sheet>
  );
}

const styles = StyleSheet.create({
  scroll: { paddingHorizontal: 16, paddingBottom: 28, gap: 16 },
  intro: { fontSize: 13.5, lineHeight: 19, paddingHorizontal: 4, marginTop: -2 },
  group: { gap: 8 },
  groupHeader: { flexDirection: "row", alignItems: "center", gap: 7, paddingHorizontal: 6 },
  brandWrap: { width: 18, height: 18, alignItems: "center", justifyContent: "center" },
  groupName: { fontSize: 13.5, lineHeight: 18, fontWeight: "600", letterSpacing: -0.1 },
  groupDevices: { fontSize: 13, lineHeight: 18, fontWeight: "500", flexShrink: 1 },
  modelBlock: { paddingVertical: 2 },
  modelRow: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    minHeight: minTap + 6,
    paddingHorizontal: 16,
    paddingVertical: 10,
    gap: 12,
  },
  modelLabelWrap: { flex: 1, minWidth: 0, flexDirection: "row", alignItems: "center", gap: 8 },
  modelTitle: { fontSize: 15.5, lineHeight: 21, letterSpacing: -0.25 },
  defaultHint: { fontSize: 12, lineHeight: 16, fontWeight: "500" },
  thinkingWrap: { paddingHorizontal: 16, paddingBottom: 14, paddingTop: 2, gap: 8 },
  thinkingLabel: { fontSize: 11.5, lineHeight: 15, fontWeight: "600", letterSpacing: 0.4, textTransform: "uppercase" },
  pillTrack: {
    flexDirection: "row",
    alignItems: "center",
    borderRadius: 12,
    borderWidth: 1,
    padding: 3,
    gap: 2,
  },
  pill: {
    flex: 1,
    minHeight: 34,
    borderRadius: 9,
    alignItems: "center",
    justifyContent: "center",
    paddingHorizontal: 6,
  },
  pillText: { fontSize: 13, lineHeight: 17, letterSpacing: -0.1 },
  clearRow: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    minHeight: 58,
    paddingHorizontal: 16,
    paddingVertical: 10,
    gap: 12,
  },
  clearText: { flex: 1, minWidth: 0, gap: 2 },
  emptyRow: { paddingHorizontal: 16, paddingVertical: 16, gap: 4 },
  emptyTitle: { fontSize: 15, lineHeight: 20, fontWeight: "600" },
  emptySub: { fontSize: 12.5, lineHeight: 17 },
});
