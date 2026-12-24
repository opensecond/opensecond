import { useState } from "react";
import { Alert, Pressable, RefreshControl, ScrollView, StyleSheet, Switch, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import type {
  AgentEscalationPolicy,
  AgentGroupMembership,
  AgentInfoResponse,
  AgentInfoUpdateRequest,
  AgentMode,
  AvailableGroupSummary,
  NotificationMode,
} from "@/api";
import { inBackground } from "@/log";
import { openChat } from "@/navigation/openChat";
import type { RootScreenProps } from "@/navigation/types";
import { api } from "@/services";
import { useAddAgentToGroup, useAgentInfo, useOpenAgentDm, useUpdateAgentInfo } from "@/state/queries";
import { queryKeys } from "@/state/query";
import { useQueryClient } from "@tanstack/react-query";
import { useTheme } from "@/theme";
import {
  Button,
  ErrorState,
  GlassCircle,
  Icon,
  Loading,
  ProgressBar,
  Segmented,
  Sheet,
  TeammateAvatar,
  Text,
  TextField,
  WarmGlow,
  castRoleFor,
  usePullRefresh,
  type IconName,
} from "@/ui";
import { availabilityLabel, modeBadgeLabel } from "@/features/chat/groupEvents";
import {
  ESCALATION_OPTIONS,
  LIMIT_PRESETS,
  NOTIFICATION_OPTIONS,
  brakeLabel,
  formatMonthlyLimitSummary,
  formatUsdFromCents,
  notificationLabel,
} from "./agentInfoModel";

const MODE_OPTIONS: readonly { value: AgentMode; label: string }[] = [
  { value: "active", label: modeBadgeLabel("active") },
  { value: "listen", label: modeBadgeLabel("listen") },
  { value: "mention", label: modeBadgeLabel("mention") },
];

export interface AgentInfoContentProps {
  info: AgentInfoResponse;
  busy?: boolean;
  onMessage: () => void;
  onVoice: () => void;
  onSearch: () => void;
  onUpdate: (patch: AgentInfoUpdateRequest) => void;
  onOpenApprovals: () => void;
  onOpenGroup: (group: AgentGroupMembership) => void;
  onChangeGroupMode: (group: AgentGroupMembership, mode: AgentMode) => void;
  onAddToGroup: (group: AvailableGroupSummary) => void;
}

/**
 * Pure presentation for W13.6L/D (Top View) & W13.7L/D (Scrolled: Groups in Common & Controls).
 * Full Warm Morning Light & Evening Dark parity using `useTheme()` tokens.
 */
export function AgentInfoContent({
  info,
  busy = false,
  onMessage,
  onVoice,
  onSearch,
  onUpdate,
  onOpenApprovals,
  onOpenGroup,
  onChangeGroupMode,
  onAddToGroup,
}: AgentInfoContentProps) {
  const { colors, radius, scheme, spacing, warm } = useTheme();
  const [editingRole, setEditingRole] = useState(false);
  const [roleDraft, setRoleDraft] = useState(info.role ?? "");
  const [instructionsDraft, setInstructionsDraft] = useState(info.instructions ?? "");
  const [expanded, setExpanded] = useState<"none" | "apps" | "approvals" | "model" | "limit">("none");
  const [addGroupOpen, setAddGroupOpen] = useState(false);
  const [customLimit, setCustomLimit] = useState(info.monthlyLimit.limitCents != null ? String(info.monthlyLimit.limitCents / 100) : "");
  const [modelDraft, setModelDraft] = useState(info.modelCompute.brain?.primary?.model ?? "");
  const [driverDraft, setDriverDraft] = useState(info.modelCompute.brain?.primary?.driver ?? "");

  const isMain = info.id === "main";
  const cardBg = scheme === "dark" ? colors.surfaceL1 : colors.surface;
  const groups = info.groupsInCommon ?? [];
  const available = info.availableGroups ?? [];
  const appItems = info.appsTools.items ?? [];

  const availDotColor =
    info.availabilityStatus === "active"
      ? colors.statusSuccess
      : info.availabilityStatus === "busy"
        ? colors.statusInfo
        : info.availabilityStatus === "idle"
          ? colors.statusWarning
          : colors.textTertiary;

  const quickActions: readonly { id: string; label: string; icon: IconName; onPress: () => void }[] = [
    { id: "message", label: "Message", icon: "chatbubble-outline", onPress: onMessage },
    { id: "voice", label: "Voice", icon: "mic-outline", onPress: onVoice },
    { id: "search", label: "Search", icon: "search-outline", onPress: onSearch },
  ];

  const countRows: readonly { id: string; label: string; icon: IconName; value: string }[] = [
    { id: "threads", label: "Threads & tasks", icon: "git-branch-outline", value: String(info.counts.threads) },
    { id: "media", label: "Media, files and links", icon: "images-outline", value: String(info.counts.media) },
    { id: "memory", label: "Memory", icon: "document-text-outline", value: `${info.counts.memory} notes` },
    { id: "starred", label: "Starred", icon: "star-outline", value: String(info.counts.starred) },
  ];

  const saveRole = () => {
    const patch: AgentInfoUpdateRequest = {};
    const nextRole = roleDraft.trim() || null;
    if (nextRole !== (info.role ?? null)) patch.role = nextRole;
    if (!isMain) {
      const nextInstr = instructionsDraft.trim() || null;
      if (nextInstr !== (info.instructions ?? null)) patch.instructions = nextInstr;
    }
    if (Object.keys(patch).length > 0) onUpdate(patch);
    setEditingRole(false);
  };

  const toggleExpand = (key: "apps" | "approvals" | "model" | "limit") => setExpanded((cur) => (cur === key ? "none" : key));

  return (
    <View testID="agent-info-content" style={[styles.root, { gap: spacing.lg }]}>
      {/* W13.6 Top View */}
      <View style={styles.hero}>
        <View
          testID="agent-info-availability"
          style={[styles.availPill, { backgroundColor: cardBg, borderColor: scheme === "dark" ? warm.glassEdge : colors.borderDefault }]}
        >
          <View style={[styles.dot, { backgroundColor: availDotColor }]} />
          <Text style={[styles.availText, { color: colors.text }]}>{availabilityLabel(info.availabilityStatus)}</Text>
        </View>
        <TeammateAvatar
          role={castRoleFor({ id: info.id, name: info.name, lead: isMain })}
          name={info.name}
          lead={isMain}
          state={!info.active ? "sleep" : info.availabilityStatus === "busy" ? "working" : "idle"}
          size={72}
        />
        <Text variant="largeTitle" style={styles.center}>
          {info.name}
        </Text>
        <Text variant="callout" tone="secondary" style={styles.center}>
          {[info.role, `${info.homeSpaceName} space`].filter(Boolean).join(" · ")}
        </Text>
      </View>

      <View testID="agent-info-quick-actions" style={styles.quickRow}>
        {quickActions.map((a) => (
          <Pressable
            key={a.id}
            testID={`agent-action-${a.id}`}
            onPress={a.onPress}
            accessibilityRole="button"
            accessibilityLabel={a.label}
            style={({ pressed }) => [styles.quickItem, { opacity: pressed ? 0.7 : 1 }]}
          >
            <View
              style={[
                styles.quickCircle,
                { backgroundColor: cardBg, borderColor: scheme === "dark" ? warm.glassEdge : colors.borderDefault },
              ]}
            >
              <Icon name={a.icon} size={20} color={colors.text} />
            </View>
            <Text variant="caption" tone="secondary" weight="500">
              {a.label}
            </Text>
          </Pressable>
        ))}
      </View>

      {/* Counts */}
      <View
        testID="agent-info-counts"
        style={[styles.card, { backgroundColor: cardBg, borderColor: colors.borderDefault, borderRadius: radius.lg }]}
      >
        {countRows.map((row, idx) => (
          <View
            key={row.id}
            style={[styles.row, idx > 0 && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}
          >
            <Icon name={row.icon} size={18} color={colors.textSecondary} />
            <Text style={styles.fill}>{row.label}</Text>
            <Text tone="secondary" weight="500">
              {row.value}
            </Text>
          </View>
        ))}
      </View>

      {/* Editable Role & Instructions */}
      <View style={[styles.card, { backgroundColor: cardBg, borderColor: colors.borderDefault, borderRadius: radius.lg }]}>
        {editingRole ? (
          <View testID="agent-role-editor" style={styles.expandPad}>
            <Text variant="footnote" weight="600" tone="secondary">
              Role subtitle
            </Text>
            <TextField
              testID="agent-role-input"
              value={roleDraft}
              onChangeText={setRoleDraft}
              placeholder="e.g. Architect"
              accessibilityLabel="Role subtitle"
            />
            {!isMain ? (
              <>
                <Text variant="footnote" weight="600" tone="secondary">
                  Instructions
                </Text>
                <TextField
                  testID="agent-instructions-input"
                  value={instructionsDraft}
                  onChangeText={setInstructionsDraft}
                  placeholder="How this agent should approach tasks…"
                  multiline
                  accessibilityLabel="Instructions"
                />
              </>
            ) : (
              <Text variant="caption" tone="tertiary">
                Main assistant uses your global preferences.
              </Text>
            )}
            <View style={styles.btnRow}>
              <Button label="Cancel" variant="secondary" onPress={() => setEditingRole(false)} />
              <Button label="Save" loading={busy} onPress={saveRole} />
            </View>
          </View>
        ) : (
          <Pressable
            testID="agent-role-row"
            onPress={() => {
              setRoleDraft(info.role ?? "");
              setInstructionsDraft(info.instructions ?? "");
              setEditingRole(true);
            }}
            style={({ pressed }) => [styles.row, pressed && { backgroundColor: colors.surfaceL3 }]}
            accessibilityRole="button"
          >
            <Icon name="person-outline" size={18} color={colors.textSecondary} />
            <View style={styles.fill}>
              <Text weight="500">Role &amp; instructions</Text>
              <Text variant="footnote" tone="secondary" numberOfLines={2}>
                {info.role || info.instructions || "Add a role or instructions…"}
              </Text>
            </View>
            <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
          </Pressable>
        )}
      </View>

      {/* W13.7 Scrolled Controls */}
      <View style={[styles.card, { backgroundColor: cardBg, borderColor: colors.borderDefault, borderRadius: radius.lg }]}>
        {/* Apps & tools */}
        <Pressable onPress={() => toggleExpand("apps")} style={styles.row} accessibilityRole="button">
          <Icon name="grid-outline" size={18} color={colors.textSecondary} />
          <Text style={styles.fill}>Apps &amp; tools</Text>
          <Text tone="secondary">{`${info.appsTools.count} apps`}</Text>
          <Icon name={expanded === "apps" ? "chevron-down" : "chevron-forward"} size={16} color={colors.textTertiary} />
        </Pressable>
        {expanded === "apps" ? (
          <View style={[styles.expandPad, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}>
            {appItems.length === 0 ? (
              <Text variant="footnote" tone="tertiary">
                No connected apps or tools yet.
              </Text>
            ) : (
              appItems.map((item) => (
                <View key={`${item.kind}:${item.name}`} style={styles.subRow}>
                  <View style={[styles.dot, { backgroundColor: item.connected ? colors.statusSuccess : colors.textTertiary }]} />
                  <View style={styles.fill}>
                    <Text variant="footnote" weight="500">
                      {item.name}
                    </Text>
                    <Text variant="caption" tone="tertiary">
                      {[item.kind, item.subtitle].filter(Boolean).join(" · ")}
                    </Text>
                  </View>
                </View>
              ))
            )}
          </View>
        ) : null}

        {/* Approvals & limits */}
        <Pressable
          onPress={() => toggleExpand("approvals")}
          style={[styles.row, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}
          accessibilityRole="button"
        >
          <Icon name="shield-checkmark-outline" size={18} color={colors.textSecondary} />
          <Text style={styles.fill}>Approvals &amp; limits</Text>
          <Text tone="secondary">{info.approvalsLimits.summary}</Text>
          <Icon name={expanded === "approvals" ? "chevron-down" : "chevron-forward"} size={16} color={colors.textTertiary} />
        </Pressable>
        {expanded === "approvals" ? (
          <View style={[styles.expandPad, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}>
            {info.approvalsLimits.pendingApprovals > 0 ? (
              <Button label={`Review ${info.approvalsLimits.pendingApprovals} pending`} variant="secondary" onPress={onOpenApprovals} />
            ) : null}
            <Text variant="footnote" weight="600" tone="secondary">
              Escalation policy
            </Text>
            <Segmented<AgentEscalationPolicy>
              accessibilityLabel="Escalation policy"
              value={info.approvalsLimits.escalationPolicy}
              onChange={(escalationPolicy) => onUpdate({ escalationPolicy })}
              options={ESCALATION_OPTIONS}
            />
            <View style={styles.subRow}>
              <Text variant="footnote" style={styles.fill}>
                Max concurrent threads
              </Text>
              <Pressable
                onPress={() =>
                  info.approvalsLimits.maxConcurrentThreads > 1 &&
                  onUpdate({ maxConcurrentThreads: info.approvalsLimits.maxConcurrentThreads - 1 })
                }
                style={[styles.stepBtn, { borderColor: colors.borderDefault }]}
                accessibilityLabel="Decrease max concurrent threads"
              >
                <Icon name="remove" size={14} color={colors.text} />
              </Pressable>
              <Text weight="600" style={styles.stepVal}>
                {info.approvalsLimits.maxConcurrentThreads}
              </Text>
              <Pressable
                onPress={() =>
                  info.approvalsLimits.maxConcurrentThreads < 32 &&
                  onUpdate({ maxConcurrentThreads: info.approvalsLimits.maxConcurrentThreads + 1 })
                }
                style={[styles.stepBtn, { borderColor: colors.borderDefault }]}
                accessibilityLabel="Increase max concurrent threads"
              >
                <Icon name="add" size={14} color={colors.text} />
              </Pressable>
            </View>
            <View style={styles.subRow}>
              <Text variant="footnote" style={styles.fill}>
                Allow worker shell commands
              </Text>
              <Switch
                value={info.approvalsLimits.workerShell}
                disabled={busy}
                onValueChange={(workerShell) => onUpdate({ workerShell })}
                accessibilityLabel="Allow worker shell commands"
              />
            </View>
          </View>
        ) : null}

        {/* Notifications */}
        <View style={[styles.expandPad, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}>
          <View style={styles.subRow}>
            <Icon name="notifications-outline" size={18} color={colors.textSecondary} />
            <Text style={styles.fill}>Notifications</Text>
            <Text tone="secondary">{notificationLabel(info.notifications)}</Text>
          </View>
          <Segmented<NotificationMode>
            accessibilityLabel="Agent notifications"
            value={info.notifications}
            onChange={(notifications) => onUpdate({ notifications })}
            options={NOTIFICATION_OPTIONS}
          />
        </View>

        {/* Model & compute */}
        <Pressable
          onPress={() => toggleExpand("model")}
          style={[styles.row, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}
          accessibilityRole="button"
        >
          <Icon name="hardware-chip-outline" size={18} color={colors.textSecondary} />
          <Text style={styles.fill}>Model &amp; compute</Text>
          <Text tone="secondary" numberOfLines={1} style={styles.metaValue}>
            {info.modelCompute.label}
          </Text>
          <Icon name={expanded === "model" ? "chevron-down" : "chevron-forward"} size={16} color={colors.textTertiary} />
        </Pressable>
        {expanded === "model" ? (
          <View style={[styles.expandPad, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}>
            <Text variant="caption" tone="tertiary">
              Leave blank to use Auto routing.
            </Text>
            <TextField
              value={driverDraft}
              onChangeText={setDriverDraft}
              placeholder={info.modelCompute.defaultProvider ?? "Provider driver (e.g. claude)"}
              autoCapitalize="none"
              autoCorrect={false}
              accessibilityLabel="Provider override"
            />
            <TextField
              value={modelDraft}
              onChangeText={setModelDraft}
              placeholder={info.modelCompute.defaultModel ?? "Model (optional)"}
              autoCapitalize="none"
              autoCorrect={false}
              accessibilityLabel="Model override"
            />
            <View style={styles.btnRow}>
              <Button
                label="Use Auto"
                variant="secondary"
                onPress={() => {
                  setDriverDraft("");
                  setModelDraft("");
                  onUpdate({ modelCompute: { primary: null, work: null } });
                  setExpanded("none");
                }}
              />
              <Button
                label="Save"
                onPress={() => {
                  const existing = info.modelCompute.brain?.primary;
                  const drv = driverDraft.trim();
                  const m = modelDraft.trim();
                  const driver = (drv || existing?.driver || "claude") as NonNullable<typeof existing>["driver"];
                  onUpdate({
                    modelCompute: {
                      primary:
                        drv || m
                          ? {
                              continuationFamily: existing?.continuationFamily ?? driver,
                              device: existing?.device ?? "server",
                              driver,
                              instanceId: existing?.instanceId ?? "default",
                              model: m || existing?.model || "",
                            }
                          : null,
                    },
                  });
                  setExpanded("none");
                }}
              />
            </View>
          </View>
        ) : null}

        {/* Monthly limit */}
        <Pressable
          onPress={() => toggleExpand("limit")}
          style={[styles.row, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}
          accessibilityRole="button"
        >
          <Icon name="card-outline" size={18} color={colors.textSecondary} />
          <View style={styles.fill}>
            <Text>Monthly limit</Text>
            <Text variant="caption" tone="tertiary">
              {brakeLabel(info.monthlyLimit.brake)}
            </Text>
          </View>
          <Text tone="secondary">{formatMonthlyLimitSummary(info.monthlyLimit)}</Text>
          <Icon name={expanded === "limit" ? "chevron-down" : "chevron-forward"} size={16} color={colors.textTertiary} />
        </Pressable>
        {expanded === "limit" ? (
          <View style={[styles.expandPad, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}>
            {info.monthlyLimit.utilizationPct != null ? <ProgressBar value={Math.min(1, info.monthlyLimit.utilizationPct / 100)} /> : null}
            <View style={styles.presetRow}>
              {LIMIT_PRESETS.map((p) => {
                const active = info.monthlyLimit.limitCents === p.cents;
                return (
                  <Pressable
                    key={p.label}
                    onPress={() => onUpdate({ monthlyLimitCents: p.cents })}
                    style={[
                      styles.presetChip,
                      {
                        backgroundColor: active ? colors.text : colors.surfaceL2,
                        borderColor: active ? colors.text : colors.borderDefault,
                      },
                    ]}
                  >
                    <Text style={{ fontSize: 12, fontWeight: "600", color: active ? colors.background : colors.textSecondary }}>
                      {p.label}
                    </Text>
                  </Pressable>
                );
              })}
            </View>
            <View style={styles.subRow}>
              <TextField
                value={customLimit}
                onChangeText={setCustomLimit}
                placeholder="Custom USD"
                keyboardType="decimal-pad"
                accessibilityLabel="Custom monthly limit USD"
                style={styles.fill}
              />
              <Button
                label="Set"
                onPress={() => {
                  const parsed = Number(customLimit.trim());
                  if (!customLimit.trim()) onUpdate({ monthlyLimitCents: null });
                  else if (Number.isFinite(parsed) && parsed >= 0) onUpdate({ monthlyLimitCents: Math.round(parsed * 100) });
                }}
              />
            </View>
            <Text variant="caption" tone="tertiary">
              {`Spent ${formatUsdFromCents(info.monthlyLimit.spentCents)} · ${info.monthlyLimit.periodMonth}`}
            </Text>
          </View>
        ) : null}

        {/* Active toggle */}
        <View style={[styles.row, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}>
          <Icon name="checkmark-circle" size={18} color={info.active ? colors.statusSuccess : colors.textTertiary} />
          <Text style={styles.fill}>Active</Text>
          <Switch
            testID="agent-info-active-switch"
            value={info.active}
            disabled={busy || isMain}
            onValueChange={(active) => onUpdate({ active })}
            accessibilityLabel={`${info.name} active`}
          />
        </View>
      </View>

      {/* Groups in Common */}
      <View testID="agent-groups-in-common" style={styles.section}>
        <View style={styles.sectionHead}>
          <Text variant="headline">{`${groups.length} ${groups.length === 1 ? "group" : "groups"} in common`}</Text>
        </View>
        <View style={[styles.card, { backgroundColor: cardBg, borderColor: colors.borderDefault, borderRadius: radius.lg }]}>
          <Pressable
            testID="agent-add-to-group-btn"
            onPress={() => setAddGroupOpen(true)}
            style={({ pressed }) => [styles.row, pressed && { backgroundColor: colors.surfaceL3 }]}
            accessibilityRole="button"
          >
            <View style={[styles.plusTile, { backgroundColor: colors.statusWarningBg, borderColor: colors.statusWarning }]}>
              <Icon name="add" size={20} color={colors.statusWarningText} />
            </View>
            <Text weight="600" style={styles.fill}>
              Add to a group
            </Text>
            <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
          </Pressable>

          {groups.map((g) => (
            <View
              key={g.room}
              testID={`agent-common-group-${g.room}`}
              style={[styles.groupItem, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: colors.borderLight }]}
            >
              <Pressable onPress={() => onOpenGroup(g)} style={styles.groupHead} accessibilityRole="button">
                <View style={styles.fill}>
                  <View style={styles.nameLine}>
                    <Text weight="500" numberOfLines={1} style={styles.shrink}>
                      {g.name}
                    </Text>
                    {g.isGuest ? (
                      <View style={[styles.badge, { backgroundColor: colors.statusErrorBg, borderColor: colors.statusError }]}>
                        <Text style={[styles.badgeText, { color: colors.statusErrorText }]}>Guest</Text>
                      </View>
                    ) : null}
                    {g.isLead ? (
                      <View style={[styles.badge, { backgroundColor: colors.statusWarningBg, borderColor: colors.statusWarning }]}>
                        <Text style={[styles.badgeText, { color: colors.statusWarningText }]}>Lead</Text>
                      </View>
                    ) : null}
                  </View>
                  <Text variant="footnote" tone="secondary" numberOfLines={1}>
                    {`${g.spaceName} · ${g.memberCount} members`}
                  </Text>
                </View>
                <View style={[styles.badge, { backgroundColor: colors.surfaceL2, borderColor: colors.borderDefault }]}>
                  <Text style={[styles.badgeText, { color: colors.textSecondary }]}>{modeBadgeLabel(g.mode)}</Text>
                </View>
              </Pressable>
              <Segmented<AgentMode>
                accessibilityLabel={`${info.name} mode in ${g.name}`}
                value={g.mode}
                onChange={(nextMode) => {
                  if (nextMode !== g.mode) onChangeGroupMode(g, nextMode);
                }}
                options={MODE_OPTIONS}
              />
            </View>
          ))}
        </View>
      </View>

      <Sheet
        visible={addGroupOpen}
        title="Add to a group"
        onClose={() => setAddGroupOpen(false)}
        right={{ label: "Done", onPress: () => setAddGroupOpen(false) }}
      >
        <ScrollView contentContainerStyle={{ paddingHorizontal: spacing.lg, paddingBottom: spacing.xl, gap: spacing.sm }}>
          {available.length === 0 ? (
            <Text variant="footnote" tone="tertiary" style={{ paddingVertical: spacing.md }}>
              {`${info.name} is already in every available group.`}
            </Text>
          ) : (
            available.map((g) => (
              <Pressable
                key={g.room}
                testID={`agent-add-group-option-${g.room}`}
                onPress={() => {
                  onAddToGroup(g);
                  setAddGroupOpen(false);
                }}
                style={({ pressed }) => [
                  styles.availGroupRow,
                  {
                    backgroundColor: pressed ? colors.surfaceL3 : cardBg,
                    borderColor: colors.borderDefault,
                    borderRadius: radius.md,
                  },
                ]}
                accessibilityRole="button"
              >
                <View style={styles.fill}>
                  <View style={styles.nameLine}>
                    <Text weight="500">{g.name}</Text>
                    {g.wouldJoinAsGuest ? (
                      <View style={[styles.badge, { backgroundColor: colors.statusErrorBg, borderColor: colors.statusError }]}>
                        <Text style={[styles.badgeText, { color: colors.statusErrorText }]}>Guest</Text>
                      </View>
                    ) : null}
                  </View>
                  <Text variant="caption" tone="secondary">
                    {g.wouldJoinAsGuest ? `${g.spaceName} · Guest — isolated to this group` : `${g.spaceName} · ${g.memberCount} members`}
                  </Text>
                </View>
                <Text
                  weight="600"
                  style={{
                    color: warm.sunInk,
                    backgroundColor: warm.sun,
                    paddingHorizontal: 10,
                    paddingVertical: 4,
                    borderRadius: 999,
                    fontSize: 12,
                  }}
                >
                  + Add
                </Text>
              </Pressable>
            ))
          )}
        </ScrollView>
      </Sheet>
    </View>
  );
}

/** Connected W13.6L/D & W13.7L/D Agent Info screen. */
export function AgentInfoScreen({ route, navigation }: RootScreenProps<"AgentInfo">) {
  const { id } = route.params;
  const { colors, spacing } = useTheme();
  const insets = useSafeAreaInsets();
  const queryClient = useQueryClient();
  const infoQuery = useAgentInfo(id);
  const updateInfo = useUpdateAgentInfo(id);
  const addToGroup = useAddAgentToGroup(id);
  const openAgentDm = useOpenAgentDm();

  const pull = usePullRefresh(async () => {
    await infoQuery.refetch();
  });

  if (infoQuery.isPending) return <Loading label="Loading agent info" />;
  if (infoQuery.isError) {
    return <ErrorState message={infoQuery.error.message} onRetry={() => inBackground(infoQuery.refetch(), "AgentInfo: refetch")} />;
  }

  const info = infoQuery.data;

  const openDm = () => {
    if (info.dmRoomId != null) {
      openChat(navigation, { room: info.dmRoomId });
      return;
    }
    openAgentDm
      .mutateAsync({ id: info.id })
      .then((res) => {
        if (res.dmRoomId != null) openChat(navigation, { room: res.dmRoomId });
      })
      .catch((err: unknown) => Alert.alert("Couldn't open chat", err instanceof Error ? err.message : "Try again."));
  };

  return (
    <View style={[styles.screen, { backgroundColor: colors.background }]}>
      <WarmGlow height={260} />
      <View style={[styles.topBar, { paddingTop: Math.max(insets.top, 12) + 4, paddingHorizontal: spacing.lg }]}>
        <GlassCircle icon="chevron-back" label="Back" onPress={() => navigation.goBack()} />
        <Text weight="600">Agent info</Text>
        <View style={{ width: 40 }} />
      </View>

      <ScrollView
        contentContainerStyle={{
          paddingHorizontal: spacing.lg,
          paddingTop: spacing.md,
          paddingBottom: Math.max(insets.bottom, 16) + spacing.xl,
        }}
        refreshControl={<RefreshControl refreshing={pull.refreshing} onRefresh={pull.onRefresh} tintColor={colors.accent} />}
      >
        <AgentInfoContent
          info={info}
          busy={updateInfo.isPending || addToGroup.isPending}
          onMessage={openDm}
          onVoice={openDm}
          onSearch={openDm}
          onUpdate={(patch) =>
            updateInfo.mutate(patch, {
              onError: (err) => Alert.alert("Couldn't update agent", err instanceof Error ? err.message : "Try again."),
            })
          }
          onOpenApprovals={() => navigation.navigate("Approvals", { agent: info.id })}
          onOpenGroup={(g) => openChat(navigation, { room: g.room })}
          onChangeGroupMode={(g, mode) => {
            inBackground(
              api.scopes
                .updateMember(g.room, info.id, { mode })
                .then(() =>
                  Promise.all([
                    queryClient.invalidateQueries({ queryKey: queryKeys.agentInfo(info.id) }),
                    queryClient.invalidateQueries({ queryKey: queryKeys.groupInfo(g.room) }),
                  ]),
                )
                .catch((err: unknown) => Alert.alert("Couldn't change mode", err instanceof Error ? err.message : "Try again.")),
              "AgentInfo: change group mode",
            );
          }}
          onAddToGroup={(g) => {
            addToGroup.mutate(
              {
                room: g.room,
                mode: "listen",
                sharePastMessages: g.wouldJoinAsGuest ? false : g.defaultSharePastMessages,
              },
              {
                onError: (err) => Alert.alert("Couldn't add to group", err instanceof Error ? err.message : "Try again."),
              },
            );
          }}
        />
      </ScrollView>
    </View>
  );
}

const styles = StyleSheet.create({
  screen: { flex: 1 },
  topBar: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", zIndex: 10 },
  root: { flexDirection: "column" },
  hero: { alignItems: "center", gap: 8 },
  center: { textAlign: "center" },
  availPill: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    paddingHorizontal: 10,
    paddingVertical: 4,
    borderRadius: 999,
    borderWidth: StyleSheet.hairlineWidth,
  },
  dot: { width: 7, height: 7, borderRadius: 4 },
  availText: { fontSize: 12, lineHeight: 15, fontWeight: "600" },
  quickRow: { flexDirection: "row", justifyContent: "space-around", paddingHorizontal: 12 },
  quickItem: { alignItems: "center", gap: 6, minWidth: 68 },
  quickCircle: {
    width: 48,
    height: 48,
    borderRadius: 24,
    borderWidth: StyleSheet.hairlineWidth,
    alignItems: "center",
    justifyContent: "center",
  },
  card: { borderWidth: StyleSheet.hairlineWidth, overflow: "hidden" },
  row: { flexDirection: "row", alignItems: "center", gap: 12, paddingHorizontal: 14, paddingVertical: 13 },
  subRow: { flexDirection: "row", alignItems: "center", gap: 10 },
  expandPad: { paddingHorizontal: 14, paddingVertical: 12, gap: 10 },
  btnRow: { flexDirection: "row", justifyContent: "flex-end", gap: 8 },
  metaValue: { maxWidth: 140 },
  stepBtn: { width: 28, height: 28, borderRadius: 14, borderWidth: 1, alignItems: "center", justifyContent: "center" },
  stepVal: { minWidth: 22, textAlign: "center" },
  presetRow: { flexDirection: "row", flexWrap: "wrap", gap: 6 },
  presetChip: { paddingHorizontal: 10, paddingVertical: 6, borderRadius: 999, borderWidth: StyleSheet.hairlineWidth },
  section: { gap: 8 },
  sectionHead: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", paddingHorizontal: 2 },
  plusTile: {
    width: 36,
    height: 36,
    borderRadius: 10,
    borderWidth: StyleSheet.hairlineWidth,
    alignItems: "center",
    justifyContent: "center",
  },
  groupItem: { paddingHorizontal: 14, paddingVertical: 12, gap: 8 },
  groupHead: { flexDirection: "row", alignItems: "center", gap: 10 },
  nameLine: { flexDirection: "row", alignItems: "center", gap: 6 },
  badge: { paddingHorizontal: 8, paddingVertical: 3, borderRadius: 999, borderWidth: StyleSheet.hairlineWidth },
  badgeText: { fontSize: 11, lineHeight: 13, fontWeight: "600" },
  availGroupRow: { flexDirection: "row", alignItems: "center", gap: 10, padding: 12, borderWidth: StyleSheet.hairlineWidth },
  fill: { flex: 1, minWidth: 0 },
  shrink: { flexShrink: 1 },
});
