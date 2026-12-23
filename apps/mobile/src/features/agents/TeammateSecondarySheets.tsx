import { useState } from "react";
import { Alert, ScrollView, StyleSheet, View } from "react-native";
import type {
  Agent,
  AgentEscalationPolicy,
  AgentRow,
  AgentSupervisionAction,
  AgentVisibilityMode,
  Approver,
  ApproverChange,
  ChannelKind,
  Policy,
  SpaceView,
  TrustedRequester,
} from "@/api";
import { kindName } from "@/features/approvals/model";
import { buildOrgTree } from "@/features/team/model";
import { useTheme } from "@/theme";
import { Button, Chip, ListRow, PickChip, Section, Sheet, Text, TextField, Toggle } from "@/ui";
import { SettingsCard, SettingsRow } from "@/ui/SettingsCard";
import { AgentModelsSection } from "./AgentModelsSection";
import {
  CONFIGURABLE_KINDS,
  FIXED_CORE_KINDS,
  policyTarget,
  removeAgentRequester,
  requestersForAgent,
  setPolicyMode,
  togglePolicyApprover,
  upsertAgentRequester,
} from "./model";
import { MONTHLY_LIMIT_PRESETS, formatCompactUsd, spaceNameOf } from "./spaceTeammates";

const CHANNEL_KINDS: readonly ChannelKind[] = ["slack", "whatsapp", "app"];

const VISIBILITY_OPTIONS: readonly { mode: AgentVisibilityMode; label: string }[] = [
  { mode: "auto", label: "Auto" },
  { mode: "home_direct", label: "Home" },
  { mode: "team_drawer", label: "Drawer" },
];

const ESCALATION_OPTIONS: readonly { policy: AgentEscalationPolicy; label: string }[] = [
  { policy: "one_hop", label: "1-hop" },
  { policy: "direct_owner", label: "Owner" },
  { policy: "manager_only", label: "Manager" },
];

function approverSubtitle(approver: Approver): string {
  if (approver.slackWorkspace && approver.slackUser) {
    return `${approver.id} · Slack ${approver.slackWorkspace} / ${approver.slackUser}`;
  }
  return approver.link ? `${approver.id} · signed links` : approver.id;
}

function formatRequesterIdentity(row: TrustedRequester): string {
  if (row.channel_kind && row.workspace && row.user) return `${row.channel_kind} · ${row.workspace} / ${row.user}`;
  if (row.channel_kind && row.user) return `${row.channel_kind} · ${row.user}`;
  return "Legacy display-name match";
}

/** Secondary sheet for inspecting and adjusting one teammate's approval rules. */
export function ApprovalsSheet({
  visible,
  agent,
  policies,
  approvers,
  busy = false,
  error,
  onSavePolicies,
  onOpenPendingApprovals,
  onClose,
}: {
  visible: boolean;
  agent: Agent;
  policies: readonly Policy[];
  approvers: readonly Approver[];
  busy?: boolean;
  error?: string | null;
  onSavePolicies: (next: Policy[]) => void;
  onOpenPendingApprovals: () => void;
  onClose: () => void;
}) {
  const { colors, spacing } = useTheme();
  const isMain = agent.id === "main";
  const [draft, setDraft] = useState<Policy[] | null>(null);
  const current = draft ?? [...policies];

  const close = () => {
    setDraft(null);
    onClose();
  };

  return (
    <Sheet visible={visible} title="Approvals" onClose={close} right={{ label: "Done", strong: true, onPress: close }}>
      <ScrollView contentContainerStyle={styles.scroll}>
        {(agent.pendingApprovals ?? 0) > 0 ? (
          <Button
            label={`Review ${agent.pendingApprovals} waiting for your OK`}
            variant="yes"
            block
            onPress={() => {
              close();
              onOpenPendingApprovals();
            }}
          />
        ) : null}

        <View style={styles.sectionBlock}>
          <Text accessibilityRole="header" style={[styles.heading, { color: colors.textTertiary }]}>
            ALWAYS ASKS YOU
          </Text>
          <SettingsCard>
            {FIXED_CORE_KINDS.map((kind) => (
              <SettingsRow key={kind} title={kindName(kind)} meta="You" chevron={false} />
            ))}
          </SettingsCard>
        </View>

        {!isMain ? (
          <View style={styles.sectionBlock}>
            <Text accessibilityRole="header" style={[styles.heading, { color: colors.textTertiary }]}>
              OTHER ACTIONS
            </Text>
            <View style={[styles.panel, { backgroundColor: colors.surface, borderColor: colors.borderDefault, gap: spacing.md }]}>
              {CONFIGURABLE_KINDS.map((kind) => {
                const target = policyTarget(current, kind);
                const selectedIds = target.mode === "external" ? target.approvers : [];
                return (
                  <View key={kind} style={{ gap: 6 }}>
                    <Text weight="600">{kindName(kind)}</Text>
                    <View style={styles.chips}>
                      <PickChip
                        label="You"
                        selected={target.mode === "owner"}
                        check
                        accessibilityLabel={`${kindName(kind)} approved by You`}
                        onPress={() => setDraft((prev) => setPolicyMode(prev ?? current, kind, "owner"))}
                      />
                      <PickChip
                        label="Auto-allow"
                        selected={target.mode === "none"}
                        check
                        accessibilityLabel={`${kindName(kind)} requires no approval`}
                        onPress={() => setDraft((prev) => setPolicyMode(prev ?? current, kind, "none"))}
                      />
                      {approvers.map((approver) => (
                        <PickChip
                          key={approver.id}
                          label={approver.name}
                          selected={selectedIds.includes(approver.id)}
                          check
                          accessibilityLabel={`${kindName(kind)} external approver ${approver.name}`}
                          onPress={() => setDraft((prev) => togglePolicyApprover(prev ?? current, kind, approver.id))}
                        />
                      ))}
                    </View>
                  </View>
                );
              })}

              {error ? (
                <Text variant="footnote" tone="danger">
                  {error}
                </Text>
              ) : null}

              <Button
                label="Save approvals"
                loading={busy}
                block
                onPress={() => {
                  onSavePolicies(current);
                  setDraft(null);
                }}
              />
            </View>
          </View>
        ) : (
          <Text variant="footnote" tone="secondary" style={styles.caption}>
            Your main assistant always asks you directly for spending, passwords, account security, and actions in your name.
          </Text>
        )}
      </ScrollView>
    </Sheet>
  );
}

/** Secondary sheet for setting a calm monthly spend limit with quick-pick presets. */
export function MonthlyLimitSheet({
  visible,
  agent,
  busy = false,
  error,
  onSaveLimit,
  onClose,
}: {
  visible: boolean;
  agent: Agent;
  busy?: boolean;
  error?: string | null;
  onSaveLimit: (limitCents: number | null) => void;
  onClose: () => void;
}) {
  const { colors } = useTheme();
  const savedLimit = agent.budget?.limitCents ?? agent.budgetLimitCents ?? null;
  const spent = agent.budget?.subtreeSpentCents ?? agent.budgetSpentCents ?? 0;
  const isPreset = MONTHLY_LIMIT_PRESETS.some((p) => p.cents === savedLimit);
  const [customMode, setCustomMode] = useState(!isPreset && savedLimit !== null);
  const [selectedCents, setSelectedCents] = useState<number | null>(savedLimit);
  const [customText, setCustomText] = useState(savedLimit != null ? String(savedLimit / 100) : "");

  const close = () => {
    setCustomMode(!isPreset && savedLimit !== null);
    setSelectedCents(savedLimit);
    setCustomText(savedLimit != null ? String(savedLimit / 100) : "");
    onClose();
  };

  const handleSave = () => {
    if (!customMode) {
      onSaveLimit(selectedCents);
      return;
    }
    const clean = customText.trim();
    if (!clean) {
      onSaveLimit(null);
      return;
    }
    const parsed = Number(clean);
    if (!Number.isFinite(parsed) || parsed < 0) return;
    onSaveLimit(Math.round(parsed * 100));
  };

  return (
    <Sheet visible={visible} title="Monthly limit" onClose={close} right={{ label: "Done", strong: true, onPress: close }}>
      <ScrollView contentContainerStyle={styles.scroll} keyboardShouldPersistTaps="handled">
        {spent > 0 ? (
          <View style={[styles.spendBanner, { backgroundColor: colors.surface, borderColor: colors.borderDefault }]}>
            <Text variant="footnote" tone="secondary">
              Used this month
            </Text>
            <Text weight="600">{formatCompactUsd(spent)}</Text>
          </View>
        ) : null}

        <View style={styles.chips}>
          {MONTHLY_LIMIT_PRESETS.map((preset) => (
            <PickChip
              key={preset.label}
              label={preset.label}
              selected={!customMode && selectedCents === preset.cents}
              check
              accessibilityLabel={`Monthly limit ${preset.label}`}
              onPress={() => {
                setCustomMode(false);
                setSelectedCents(preset.cents);
              }}
            />
          ))}
          <PickChip
            label="Custom"
            selected={customMode}
            check
            accessibilityLabel="Custom monthly limit"
            onPress={() => setCustomMode(true)}
          />
        </View>

        {customMode ? (
          <TextField
            value={customText}
            onChangeText={setCustomText}
            placeholder="Monthly limit in USD (e.g. 40)"
            keyboardType="decimal-pad"
            accessibilityLabel="Custom monthly limit in USD"
          />
        ) : null}

        <Text variant="footnote" tone="secondary" style={styles.caption}>
          Pauses automatically and asks you if the monthly limit is reached.
        </Text>

        {error ? (
          <Text variant="footnote" tone="danger">
            {error}
          </Text>
        ) : null}

        <Button label="Save limit" loading={busy} block onPress={handleSave} />
      </ScrollView>
    </Sheet>
  );
}

/**
 * Secondary "Manual & advanced settings" sheet preserving 100% of power-user controls
 * (raw instructions/prompt editor, AI & Speed models, Space & reporting, external approvers,
 * trusted senders, internal ID, and Delete teammate) off the calm main teammate surface.
 */
export function AdvancedTeammateSheet({
  visible,
  agent,
  allAgents,
  policies,
  approvers,
  allRequesters,
  spaces,
  busy = false,
  error,
  onSavePersona,
  onSavePolicies,
  onSaveSupervision,
  onSupervisionAction,
  onSaveRequesters,
  onCreateApprover,
  onUpdateApprover,
  onDeleteApprover,
  onDeleteAgent,
  onClose,
}: {
  visible: boolean;
  agent: Agent;
  allAgents: readonly AgentRow[];
  policies: readonly Policy[];
  approvers: readonly Approver[];
  allRequesters: readonly TrustedRequester[];
  spaces: readonly SpaceView[];
  busy?: boolean;
  error?: string | null;
  onSavePersona: (persona: string | null) => void;
  onSavePolicies: (next: Policy[]) => void;
  onSaveSupervision: (change: {
    reportsTo?: string | null;
    visibilityMode?: AgentVisibilityMode;
    escalationPolicy?: AgentEscalationPolicy;
  }) => void;
  onSupervisionAction: (action: AgentSupervisionAction) => void;
  onSaveRequesters: (next: TrustedRequester[]) => void;
  onCreateApprover: (approver: Approver) => void;
  onUpdateApprover: (id: string, change: ApproverChange) => void;
  onDeleteApprover: (id: string) => void;
  onDeleteAgent: () => void;
  onClose: () => void;
}) {
  const { spacing } = useTheme();
  const isMain = agent.id === "main";
  const savedPersona = agent.persona ?? "";
  const [personaDraft, setPersonaDraft] = useState<string | null>(null);
  const persona = personaDraft ?? savedPersona;
  const personaDirty = personaDraft !== null && personaDraft !== savedPersona;
  const [policiesDraft, setPoliciesDraft] = useState<Policy[] | null>(null);
  const activePolicies = policiesDraft ?? [...policies];

  const [reqOpen, setReqOpen] = useState(false);
  const [reqLabel, setReqLabel] = useState("");
  const [reqKind, setReqKind] = useState<ChannelKind>("slack");
  const [reqWorkspace, setReqWorkspace] = useState("");
  const [reqUser, setReqUser] = useState("");

  const [appMode, setAppMode] = useState<"closed" | "create" | string>("closed");
  const [appId, setAppId] = useState("");
  const [appName, setAppName] = useState("");
  const [appWs, setAppWs] = useState("");
  const [appUser, setAppUser] = useState("");
  const [appLink, setAppLink] = useState(true);

  const scopedRequesters = requestersForAgent(allRequesters, agent.id);
  const treeNode = findTreeNode(buildOrgTree(allAgents), agent.id);
  const managerCandidates = treeNode?.managerCandidates ?? [];
  const vis: AgentVisibilityMode = agent.visibilityMode ?? "auto";
  const escPolicy: AgentEscalationPolicy = agent.escalationPolicy ?? "one_hop";
  const spaceLabel = spaceNameOf(agent.homeSpace ?? 1, spaces);

  const close = () => {
    setPersonaDraft(null);
    setPoliciesDraft(null);
    setReqOpen(false);
    setAppMode("closed");
    onClose();
  };

  const addRequester = () => {
    if (!reqLabel.trim() || !reqUser.trim()) return;
    onSaveRequesters(
      upsertAgentRequester(allRequesters, {
        agent: agent.id,
        requester: reqLabel,
        channelKind: reqKind,
        workspace: reqKind === "slack" ? reqWorkspace : undefined,
        user: reqUser,
      }),
    );
    setReqOpen(false);
    setReqLabel("");
    setReqWorkspace("");
    setReqUser("");
  };

  const saveApprover = () => {
    const cleanName = appName.trim();
    const cleanWs = appWs.trim() || null;
    const cleanUser = appUser.trim() || null;
    if (appMode === "create") {
      const cleanId = appId.trim();
      if (!cleanId || !cleanName) return;
      onCreateApprover({ id: cleanId, name: cleanName, slackWorkspace: cleanWs, slackUser: cleanUser, link: appLink });
      setAppMode("closed");
      return;
    }
    onUpdateApprover(appMode, { ...(cleanName ? { name: cleanName } : {}), slackWorkspace: cleanWs, slackUser: cleanUser, link: appLink });
    setAppMode("closed");
  };

  const confirmDelete = () => {
    Alert.alert(`Delete ${agent.name}?`, "This removes the teammate and its configuration.", [
      { text: "Cancel", style: "cancel" },
      {
        text: "Delete",
        style: "destructive",
        onPress: () => {
          close();
          onDeleteAgent();
        },
      },
    ]);
  };

  return (
    <Sheet visible={visible} title="Manual & advanced" onClose={close} right={{ label: "Done", strong: true, onPress: close }}>
      <ScrollView contentContainerStyle={[styles.scroll, { gap: spacing.lg }]} keyboardShouldPersistTaps="handled">
        {!isMain ? (
          <Section title="Instructions">
            <View style={{ padding: spacing.md, gap: spacing.sm }}>
              <TextField
                value={persona}
                onChangeText={setPersonaDraft}
                multiline
                placeholder="System prompt and instructions"
                accessibilityLabel="Agent instructions"
              />
              {personaDirty ? (
                <Button
                  label="Save instructions"
                  loading={busy}
                  onPress={() => {
                    onSavePersona(persona.trim() || null);
                    setPersonaDraft(null);
                  }}
                />
              ) : null}
            </View>
          </Section>
        ) : null}

        {(agent.dmRoomId ?? agent.room) != null ? (
          <AgentModelsSection agentId={agent.id} room={(agent.dmRoomId ?? agent.room)!} enabled={visible} />
        ) : null}

        <Section title="Space & reporting" subtitle={`Space: ${spaceLabel}`}>
          <View style={{ padding: spacing.md, gap: spacing.sm }}>
            {!isMain ? (
              <View style={{ gap: 6 }}>
                <Text variant="footnote" tone="secondary">
                  Reports to
                </Text>
                <View style={styles.chips}>
                  <PickChip
                    label="Owner"
                    selected={agent.reportsTo == null}
                    check
                    accessibilityLabel={`Reports to Owner`}
                    onPress={() => onSaveSupervision({ reportsTo: null })}
                  />
                  {managerCandidates.map((cand) => (
                    <PickChip
                      key={cand.id}
                      label={cand.name}
                      selected={agent.reportsTo === cand.id}
                      check
                      accessibilityLabel={`Reports to ${cand.name}`}
                      onPress={() => onSaveSupervision({ reportsTo: cand.id })}
                    />
                  ))}
                </View>
              </View>
            ) : null}

            <View style={{ gap: 6 }}>
              <Text variant="footnote" tone="secondary">
                Visibility
              </Text>
              <View style={styles.chips}>
                {VISIBILITY_OPTIONS.map((opt) => (
                  <PickChip
                    key={opt.mode}
                    label={opt.label}
                    selected={vis === opt.mode}
                    check
                    dim={busy || (isMain && opt.mode === "team_drawer")}
                    accessibilityLabel={`Visibility ${opt.label}`}
                    onPress={() => {
                      if (!(isMain && opt.mode === "team_drawer")) onSaveSupervision({ visibilityMode: opt.mode });
                    }}
                  />
                ))}
              </View>
            </View>

            <View style={{ gap: 6 }}>
              <Text variant="footnote" tone="secondary">
                Escalation
              </Text>
              <View style={styles.chips}>
                {ESCALATION_OPTIONS.map((opt) => (
                  <PickChip
                    key={opt.policy}
                    label={opt.label}
                    selected={escPolicy === opt.policy}
                    check
                    accessibilityLabel={`Escalation ${opt.label}`}
                    onPress={() => onSaveSupervision({ escalationPolicy: opt.policy })}
                  />
                ))}
              </View>
            </View>

            {agent.reportsTo || agent.escalationNote ? (
              <View style={styles.chips}>
                {agent.reportsTo ? (
                  <Button label="Take over" variant="secondary" disabled={busy} onPress={() => onSupervisionAction("takeover")} />
                ) : null}
                {agent.escalationNote ? (
                  <Button label="Resolve" variant="secondary" disabled={busy} onPress={() => onSupervisionAction("resolve")} />
                ) : null}
              </View>
            ) : null}
          </View>
        </Section>

        {!isMain ? (
          <Section title="Individual action rules">
            <View style={{ padding: spacing.md, gap: spacing.sm }}>
              {CONFIGURABLE_KINDS.map((kind) => {
                const target = policyTarget(activePolicies, kind);
                const selectedIds = target.mode === "external" ? target.approvers : [];
                return (
                  <View key={kind} style={{ gap: 6 }}>
                    <Text weight="600">{kindName(kind)}</Text>
                    <View style={styles.chips}>
                      <PickChip
                        label="You"
                        selected={target.mode === "owner"}
                        check
                        accessibilityLabel={`${kindName(kind)} owner`}
                        onPress={() => setPoliciesDraft((prev) => setPolicyMode(prev ?? activePolicies, kind, "owner"))}
                      />
                      <PickChip
                        label="Auto-allow"
                        selected={target.mode === "none"}
                        check
                        accessibilityLabel={`${kindName(kind)} none`}
                        onPress={() => setPoliciesDraft((prev) => setPolicyMode(prev ?? activePolicies, kind, "none"))}
                      />
                      {approvers.map((approver) => (
                        <PickChip
                          key={approver.id}
                          label={approver.name}
                          selected={selectedIds.includes(approver.id)}
                          check
                          accessibilityLabel={`${kindName(kind)} ${approver.name}`}
                          onPress={() => setPoliciesDraft((prev) => togglePolicyApprover(prev ?? activePolicies, kind, approver.id))}
                        />
                      ))}
                    </View>
                  </View>
                );
              })}
              <Button
                label="Save action rules"
                variant="secondary"
                loading={busy}
                onPress={() => {
                  onSavePolicies(activePolicies);
                  setPoliciesDraft(null);
                }}
              />
            </View>
          </Section>
        ) : null}

        <Section title="External approvers" count={approvers.length}>
          {approvers.length === 0 ? (
            <ListRow title="None configured" subtitle="Add a reusable approver with a Slack identity or signed link." />
          ) : (
            approvers.map((approver) => (
              <ListRow
                key={approver.id}
                icon="shield-checkmark-outline"
                title={approver.name}
                subtitle={approverSubtitle(approver)}
                onPress={() => {
                  setAppMode(approver.id);
                  setAppId(approver.id);
                  setAppName(approver.name);
                  setAppWs(approver.slackWorkspace ?? "");
                  setAppUser(approver.slackUser ?? "");
                  setAppLink(Boolean(approver.link));
                }}
                trailing={
                  <Button
                    label="Remove"
                    variant="destructive"
                    disabled={busy}
                    accessibilityLabel={`Remove external approver ${approver.name}`}
                    onPress={() => onDeleteApprover(approver.id)}
                  />
                }
              />
            ))
          )}
          {appMode === "closed" ? (
            <View style={{ padding: spacing.md }}>
              <Button
                label="Add external approver"
                variant="secondary"
                icon="add-outline"
                onPress={() => {
                  setAppMode("create");
                  setAppId("");
                  setAppName("");
                  setAppWs("");
                  setAppUser("");
                  setAppLink(true);
                }}
              />
            </View>
          ) : (
            <View style={{ padding: spacing.md, gap: spacing.sm }}>
              {appMode === "create" ? (
                <TextField
                  value={appId}
                  onChangeText={setAppId}
                  placeholder="Approver id (e.g. finance-lead)"
                  accessibilityLabel="Approver id"
                  autoCapitalize="none"
                  autoCorrect={false}
                />
              ) : null}
              <TextField value={appName} onChangeText={setAppName} placeholder="Display name" accessibilityLabel="Approver name" />
              <TextField
                value={appWs}
                onChangeText={setAppWs}
                placeholder="Slack workspace id (optional)"
                accessibilityLabel="Slack workspace id"
                autoCapitalize="none"
                autoCorrect={false}
              />
              <TextField
                value={appUser}
                onChangeText={setAppUser}
                placeholder="Slack user id (optional)"
                accessibilityLabel="Slack user id"
                autoCapitalize="none"
                autoCorrect={false}
              />
              <View style={styles.toggleRow}>
                <Text>Allow signed approval links</Text>
                <Toggle value={appLink} onChange={setAppLink} label="Allow signed approval links" />
              </View>
              <View style={styles.endRow}>
                <Button label="Cancel" variant="plain" onPress={() => setAppMode("closed")} />
                <Button
                  label="Save approver"
                  loading={busy}
                  disabled={!appName.trim() || (appMode === "create" && !appId.trim())}
                  onPress={saveApprover}
                />
              </View>
            </View>
          )}
        </Section>

        {!isMain ? (
          <Section title="Trusted senders" count={scopedRequesters.length}>
            {scopedRequesters.length === 0 ? (
              <ListRow title="None configured" subtitle="Add a verified Slack, WhatsApp, or app sender identity." />
            ) : (
              scopedRequesters.map((row, idx) => (
                <ListRow
                  key={`${row.channel_kind ?? "legacy"}-${row.user ?? row.requester}-${idx}`}
                  title={row.requester}
                  subtitle={formatRequesterIdentity(row)}
                  trailing={
                    <Button
                      label="Remove"
                      variant="destructive"
                      disabled={busy}
                      accessibilityLabel={`Remove trusted sender ${row.requester}`}
                      onPress={() => onSaveRequesters(removeAgentRequester(allRequesters, row))}
                    />
                  }
                />
              ))
            )}
            {reqOpen ? (
              <View style={{ padding: spacing.md, gap: spacing.sm }}>
                <View style={styles.chips}>
                  {CHANNEL_KINDS.map((kind) => (
                    <PickChip
                      key={kind}
                      label={kind}
                      selected={reqKind === kind}
                      check
                      accessibilityLabel={`Channel ${kind}`}
                      onPress={() => setReqKind(kind)}
                    />
                  ))}
                </View>
                <TextField
                  value={reqLabel}
                  onChangeText={setReqLabel}
                  placeholder="Display label"
                  accessibilityLabel="Trusted sender label"
                />
                {reqKind === "slack" ? (
                  <TextField
                    value={reqWorkspace}
                    onChangeText={setReqWorkspace}
                    placeholder="Slack workspace id"
                    accessibilityLabel="Slack workspace id"
                    autoCapitalize="none"
                    autoCorrect={false}
                  />
                ) : null}
                <TextField
                  value={reqUser}
                  onChangeText={setReqUser}
                  placeholder="Verified user id"
                  accessibilityLabel="Verified user id"
                  autoCapitalize="none"
                  autoCorrect={false}
                />
                <View style={styles.endRow}>
                  <Button label="Cancel" variant="plain" onPress={() => setReqOpen(false)} />
                  <Button label="Add sender" loading={busy} disabled={!reqLabel.trim() || !reqUser.trim()} onPress={addRequester} />
                </View>
              </View>
            ) : (
              <View style={{ padding: spacing.md }}>
                <Button label="Add trusted sender" variant="secondary" icon="add-outline" onPress={() => setReqOpen(true)} />
              </View>
            )}
          </Section>
        ) : null}

        <Section title="Details">
          <ListRow title="Internal ID" trailing={<Chip label={agent.id} />} />
          <ListRow title="Principal" subtitle={agent.principal} />
          {!isMain ? (
            <View style={{ padding: spacing.md }}>
              <Button label="Delete teammate" variant="destructive" icon="trash-outline" block onPress={confirmDelete} />
            </View>
          ) : null}
        </Section>

        {error ? (
          <Text variant="footnote" tone="danger">
            {error}
          </Text>
        ) : null}
      </ScrollView>
    </Sheet>
  );
}

function findTreeNode(nodes: ReturnType<typeof buildOrgTree>, id: string): ReturnType<typeof buildOrgTree>[number] | null {
  for (const node of nodes) {
    if (node.agent.id === id) return node;
    const found = findTreeNode(node.children, id);
    if (found) return found;
  }
  return null;
}

const styles = StyleSheet.create({
  scroll: { paddingHorizontal: 16, paddingTop: 6, paddingBottom: 28, gap: 16 },
  sectionBlock: { gap: 8 },
  heading: { fontSize: 12, lineHeight: 16, fontWeight: "600", letterSpacing: 0.7, paddingHorizontal: 6 },
  panel: { borderRadius: 18, borderWidth: 1, padding: 14 },
  chips: { flexDirection: "row", flexWrap: "wrap", gap: 8 },
  caption: { paddingHorizontal: 6, lineHeight: 18 },
  spendBanner: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    borderRadius: 14,
    borderWidth: 1,
    paddingHorizontal: 14,
    paddingVertical: 11,
  },
  toggleRow: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  endRow: { flexDirection: "row", justifyContent: "flex-end", gap: 8 },
});
