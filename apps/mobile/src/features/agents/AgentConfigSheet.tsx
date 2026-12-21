import { ScrollView, StyleSheet, View } from "react-native";
import type { AgentBrainView, PickerInstance } from "@/api";
import { useTheme } from "@/theme";
import { Sheet, TeammateAvatar, Text } from "@/ui";
import { SettingsCard, SettingsRow } from "@/ui/SettingsCard";
import { castRoleFor } from "@/ui/cast";
import type { AgentModelRole } from "./agentModels";
import { AgentModelsSection, AgentModelsSectionView } from "./AgentModelsSection";

export interface AgentConfigSheetViewProps {
  agentId: string;
  agentName: string;
  roleLine?: string;
  brain: AgentBrainView | null;
  instances: readonly PickerInstance[];
  busy?: boolean;
  error?: string | null;
  onOpenRole: (role: AgentModelRole) => void;
  onToggleLowEffort: (value: boolean) => void;
  onToggleStrictProvider: (value: boolean) => void;
  onOpenDetails?: () => void;
}

/**
 * Pure body of the Mobile Agent Configuration Sheet: warm identity card, `MODELS` two-role section, and deeper
 * settings shortcuts (persona & approval policies).
 */
export function AgentConfigSheetContent({
  agentId,
  agentName,
  roleLine,
  brain,
  instances,
  busy = false,
  error,
  onOpenRole,
  onToggleLowEffort,
  onToggleStrictProvider,
  onOpenDetails,
}: AgentConfigSheetViewProps) {
  const { colors, warm } = useTheme();
  const isMain = agentId === "main";
  const subtitle = roleLine ?? (isMain ? "Lead agent · Personal Space" : "Configured agent");

  return (
    <ScrollView contentContainerStyle={styles.scroll}>
      <View style={[styles.identityCard, { backgroundColor: colors.surfaceL2, borderColor: warm.glassEdge }]}>
        <TeammateAvatar role={castRoleFor({ id: agentId, name: agentName })} name={agentName} lead={isMain} size={44} />
        <View style={styles.identityText}>
          <Text numberOfLines={1} style={[styles.identityName, { color: colors.text }]}>
            {agentName}
          </Text>
          <Text numberOfLines={1} style={[styles.identitySub, { color: colors.textSecondary }]}>
            {subtitle}
          </Text>
        </View>
        <View style={[styles.statusBadge, { backgroundColor: colors.controlFill, borderColor: warm.glassEdge }]}>
          <View style={[styles.statusDot, { backgroundColor: warm.okDot }]} />
          <Text style={[styles.statusText, { color: colors.textSecondary }]}>Active</Text>
        </View>
      </View>

      <AgentModelsSectionView
        brain={brain}
        instances={instances}
        busy={busy}
        error={error}
        onOpenRole={onOpenRole}
        onToggleLowEffort={onToggleLowEffort}
        onToggleStrictProvider={onToggleStrictProvider}
      />

      {onOpenDetails ? (
        <View style={styles.moreSection}>
          <Text accessibilityRole="header" style={[styles.heading, { color: colors.textSecondary }]}>
            AGENT
          </Text>
          <SettingsCard inset={57}>
            <SettingsRow
              icon="document-text-outline"
              title="Persona & instructions"
              subtitle="Identity, enabled state and notes"
              onPress={onOpenDetails}
            />
            <SettingsRow
              icon="shield-checkmark-outline"
              title="Approval policies"
              subtitle="Review rules and trusted requesters"
              onPress={onOpenDetails}
            />
          </SettingsCard>
        </View>
      ) : null}
    </ScrollView>
  );
}

/**
 * Mobile Agent Configuration Sheet: opened from Chat's title menu, `ChannelSheets` roster rows, or any agent sheet
 * trigger. Hosts the two-role `MODELS` section and links to `AgentDetail` for persona and approval policies.
 */
export function AgentConfigSheet({
  visible,
  agentId,
  agentName,
  room,
  onClose,
  onOpenDetails,
}: {
  visible: boolean;
  agentId: string;
  agentName: string;
  room: number;
  onClose: () => void;
  onOpenDetails?: (agent: { id: string; name: string }) => void;
}) {
  const { colors, warm } = useTheme();
  const isMain = agentId === "main";

  return (
    <Sheet visible={visible} title={agentName} onClose={onClose} right={{ label: "Done", strong: true, onPress: onClose }}>
      <ScrollView contentContainerStyle={styles.scroll}>
        <View style={[styles.identityCard, { backgroundColor: colors.surfaceL2, borderColor: warm.glassEdge }]}>
          <TeammateAvatar role={castRoleFor({ id: agentId, name: agentName })} name={agentName} lead={isMain} size={44} />
          <View style={styles.identityText}>
            <Text numberOfLines={1} style={[styles.identityName, { color: colors.text }]}>
              {agentName}
            </Text>
            <Text numberOfLines={1} style={[styles.identitySub, { color: colors.textSecondary }]}>
              {isMain ? "Lead agent · Personal Space" : "Configured agent"}
            </Text>
          </View>
          <View style={[styles.statusBadge, { backgroundColor: colors.controlFill, borderColor: warm.glassEdge }]}>
            <View style={[styles.statusDot, { backgroundColor: warm.okDot }]} />
            <Text style={[styles.statusText, { color: colors.textSecondary }]}>Active</Text>
          </View>
        </View>

        <AgentModelsSection agentId={agentId} room={room} enabled={visible} />

        {onOpenDetails ? (
          <View style={styles.moreSection}>
            <Text accessibilityRole="header" style={[styles.heading, { color: colors.textSecondary }]}>
              AGENT
            </Text>
            <SettingsCard inset={57}>
              <SettingsRow
                icon="document-text-outline"
                title="Persona & instructions"
                subtitle="Identity, enabled state and notes"
                onPress={() => {
                  onClose();
                  onOpenDetails({ id: agentId, name: agentName });
                }}
              />
              <SettingsRow
                icon="shield-checkmark-outline"
                title="Approval policies"
                subtitle="Review rules and trusted requesters"
                onPress={() => {
                  onClose();
                  onOpenDetails({ id: agentId, name: agentName });
                }}
              />
            </SettingsCard>
          </View>
        ) : null}
      </ScrollView>
    </Sheet>
  );
}

const styles = StyleSheet.create({
  scroll: { paddingHorizontal: 16, paddingBottom: 28, gap: 20 },
  identityCard: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    borderRadius: 20,
    borderWidth: 1,
    paddingHorizontal: 14,
    paddingVertical: 12,
  },
  identityText: { flex: 1, minWidth: 0, gap: 2 },
  identityName: { fontSize: 16.5, lineHeight: 21, fontWeight: "700", letterSpacing: -0.3 },
  identitySub: { fontSize: 13, lineHeight: 17 },
  statusBadge: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    borderRadius: 999,
    borderWidth: 1,
    paddingHorizontal: 10,
    paddingVertical: 4,
  },
  statusDot: { width: 6, height: 6, borderRadius: 3 },
  statusText: { fontSize: 12, lineHeight: 15, fontWeight: "600" },
  moreSection: { gap: 8 },
  heading: {
    fontSize: 12,
    lineHeight: 16,
    fontWeight: "600",
    letterSpacing: 0.7,
    paddingHorizontal: 6,
  },
});
