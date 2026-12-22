import { useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import type { Agent, AgentRow, Approver, ChannelKind, Policy, TrustedRequester } from "@/api";
import { kindName } from "@/features/approvals/model";
import { buildOrgTree, type OrgTreeNode } from "@/features/team/model";
import { inBackground } from "@/log";
import { openChat } from "@/navigation/openChat";
import type { RootScreenProps } from "@/navigation/types";
import {
  useAgent,
  useAgentSupervisionAction,
  useApprovers,
  useOpenSecondState,
  useReplaceAgentPolicies,
  useReplaceTrustedRequesters,
  useTrustedRequesters,
  useUpdateAgent,
  useUpdateAgentSupervision,
} from "@/state/queries";
import { useTheme } from "@/theme";
import {
  ActionSheet,
  Button,
  Chip,
  ErrorState,
  ListRow,
  Loading,
  PickChip,
  Screen,
  Section,
  TeammateAvatar,
  Text,
  TextField,
  castRoleFor,
  usePullRefresh,
} from "@/ui";
import { SettingsCard, SettingsRow, SettingsSwitch } from "@/ui/SettingsCard";
import { AgentModelsSection } from "./AgentModelsSection";
import {
  BUDGET_PRESETS,
  ESCALATION_CHOICES,
  VISIBILITY_CHOICES,
  activeBudgetPreset,
  friendlyBudgetLine,
  friendlyManagerName,
  friendlyProfileSubtitle,
  friendlyStatus,
  friendlyWorksWithOption,
  isPauseAndAskMeEnabled,
  parseBudgetDollarsToCents,
  pauseAndAskMePatch,
} from "./friendly";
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

const CHANNEL_KINDS: readonly ChannelKind[] = ["slack", "whatsapp", "app"];

function findNode(nodes: readonly OrgTreeNode[], id: string): OrgTreeNode | null {
  for (const node of nodes) {
    if (node.agent.id === id) return node;
    const found = findNode(node.children, id);
    if (found) return found;
  }
  return null;
}

export interface AgentDetailContentProps {
  agent: Agent;
  allAgents: readonly AgentRow[];
  policies: readonly Policy[];
  policiesDirty: boolean;
  allApprovers: readonly Approver[];
  scopedRequesters: readonly TrustedRequester[];
  personaDraft: string | null;
  savingPersona?: boolean;
  togglingEnabled?: boolean;
  savingSupervision?: boolean;
  runningAction?: boolean;
  savingPolicies?: boolean;
  savingRequesters?: boolean;
  supervisionError?: string | null;
  mutationError?: string | null;
  onChangePersona: (next: string) => void;
  onSavePersona: () => void;
  onCancelPersona: () => void;
  onToggleEnabled: (next: boolean) => void;
  onOpenChat: () => void;
  onPickWorksWith: () => void;
  onSelectBudgetPreset: (cents: number | null) => void;
  onTogglePauseAndAsk: (next: boolean) => void;
  onMoveToHome: () => void;
  onResolveEscalation: () => void;
  onSetPolicyMode: (kind: string, mode: "owner" | "none") => void;
  onTogglePolicyApprover: (kind: string, approverId: string) => void;
  onSavePolicies: () => void;
  onAddRequester: (input: { requester: string; channelKind: ChannelKind; workspace?: string; user: string }) => void;
  onRemoveRequester: (target: TrustedRequester) => void;
  aiSection: ReactNode;
}

/**
 * Pure unified Teammate profile & settings view:
 * 1. Top profile card with instant Active/Paused toggle (no internal slug visible)
 * 2. "What they do" editor with dirty-only "Save changes"
 * 3. "Team & limits" (Works with, Monthly limit presets, Pause & ask me if reached)
 * 4. "Needs your OK" (activity summary, permissions, trusted senders)
 * 5. Collapsible "AI & Speed (Advanced)" slot
 */
export function AgentDetailContent({
  agent,
  allAgents,
  policies,
  policiesDirty,
  allApprovers,
  scopedRequesters,
  personaDraft,
  savingPersona = false,
  togglingEnabled = false,
  savingSupervision = false,
  runningAction = false,
  savingPolicies = false,
  savingRequesters = false,
  supervisionError,
  mutationError,
  onChangePersona,
  onSavePersona,
  onCancelPersona,
  onToggleEnabled,
  onOpenChat,
  onPickWorksWith,
  onSelectBudgetPreset,
  onTogglePauseAndAsk,
  onMoveToHome,
  onResolveEscalation,
  onSetPolicyMode,
  onTogglePolicyApprover,
  onSavePolicies,
  onAddRequester,
  onRemoveRequester,
  aiSection,
}: AgentDetailContentProps) {
  const { colors, spacing, radius, warm } = useTheme();
  const isMain = agent.id === "main";
  const persona = personaDraft ?? agent.persona ?? "";
  const personaDirty = personaDraft !== null && personaDraft.trim() !== (agent.persona ?? "").trim();
  const status = friendlyStatus(agent);
  const managerName = friendlyManagerName(agent, allAgents);
  const subtitle = friendlyProfileSubtitle(agent, allAgents);
  const budget = friendlyBudgetLine(agent);
  const preset = activeBudgetPreset(agent.budgetLimitCents);

  const [customOpen, setCustomOpen] = useState(preset === "custom");
  const [customDraft, setCustomDraft] = useState(agent.budgetLimitCents != null ? (agent.budgetLimitCents / 100).toFixed(2) : "");
  const [reqOpen, setReqOpen] = useState(false);
  const [reqLabel, setReqLabel] = useState("");
  const [reqKind, setReqKind] = useState<ChannelKind>("slack");
  const [reqWorkspace, setReqWorkspace] = useState("");
  const [reqUser, setReqUser] = useState("");

  const customParsed = parseBudgetDollarsToCents(customDraft);
  const customDirty = customParsed !== "invalid" && customParsed !== (agent.budgetLimitCents ?? null);
  const pauseOnLimit = isPauseAndAskMeEnabled(agent);

  const submitCustomLimit = () => {
    if (customParsed === "invalid") return;
    onSelectBudgetPreset(customParsed);
  };

  const submitRequester = () => {
    if (!reqLabel.trim() || !reqUser.trim()) return;
    onAddRequester({
      requester: reqLabel,
      channelKind: reqKind,
      workspace: reqKind === "slack" ? reqWorkspace : undefined,
      user: reqUser,
    });
    setReqOpen(false);
    setReqLabel("");
    setReqWorkspace("");
    setReqUser("");
  };

  return (
    <View style={{ gap: spacing.lg }}>
      {/* 1. Top Profile Card */}
      <View
        testID="teammate-profile-card"
        style={[
          styles.profileCard,
          {
            backgroundColor: colors.surfaceL2,
            borderColor: warm.glassEdge,
            borderRadius: radius.lg,
            padding: spacing.md,
            gap: spacing.md,
          },
        ]}
      >
        <View style={[styles.profileTop, { gap: spacing.md }]}>
          <TeammateAvatar role={castRoleFor({ id: agent.id, name: agent.name, lead: isMain })} name={agent.name} lead={isMain} size={48} />
          <View style={styles.copy}>
            <View style={[styles.nameRow, { gap: spacing.xs + 2 }]}>
              <Text variant="headline" numberOfLines={1} style={styles.name}>
                {agent.name}
              </Text>
              <Chip label={status.label} tone={status.tone} />
            </View>
            <Text variant="footnote" tone="secondary" numberOfLines={2}>
              {subtitle}
            </Text>
          </View>
        </View>

        <View style={[styles.profileActions, { borderTopColor: warm.glassEdge, paddingTop: spacing.sm }]}>
          {!isMain ? (
            <View style={styles.statusSwitchWrap}>
              <Text weight="600">{agent.enabled ? "Active" : "Paused"}</Text>
              <SettingsSwitch
                testID="teammate-active-toggle"
                value={agent.enabled}
                disabled={togglingEnabled}
                label={`Active status for ${agent.name}`}
                onChange={onToggleEnabled}
              />
            </View>
          ) : (
            <Text variant="footnote" tone="secondary">
              Your main assistant
            </Text>
          )}
          <Button label="Chat" variant="secondary" accessibilityLabel={`Chat with ${agent.name}`} onPress={onOpenChat} />
        </View>
      </View>

      {/* 2. What they do */}
      <View testID="teammate-what-they-do">
        <Section title="What they do" subtitle="Describe their role, tone, and what they should handle for you.">
          {isMain ? (
            <ListRow
              key="main-note"
              title="Helps coordinate your team"
              subtitle="Answers you directly across your Spaces and helps look after your teammates."
            />
          ) : (
            <View style={{ padding: spacing.md, gap: spacing.sm }}>
              <TextField
                testID="teammate-persona-input"
                value={persona}
                onChangeText={onChangePersona}
                multiline
                placeholder="e.g. Replies warmly to questions and drafts updates for your review."
                accessibilityLabel="What they do"
              />
              {personaDirty ? (
                <View testID="teammate-persona-actions" style={styles.dirtyActions}>
                  <Button label="Cancel" variant="plain" onPress={onCancelPersona} />
                  <Button label="Save changes" loading={savingPersona} onPress={onSavePersona} />
                </View>
              ) : null}
            </View>
          )}
        </Section>
      </View>

      {/* 3. Team & limits */}
      <View testID="teammate-team-limits">
        <Section title="Team & limits">
          <SettingsCard inset={16}>
            <SettingsRow
              testID="teammate-works-with-row"
              title="Works with"
              subtitle={friendlyWorksWithOption(managerName)}
              onPress={isMain ? undefined : onPickWorksWith}
              chevron={!isMain}
            />

            <View style={{ padding: spacing.md, gap: spacing.sm }}>
              <View style={styles.limitHeader}>
                <Text weight="600">Monthly limit</Text>
                {budget ? (
                  <Text variant="footnote" tone={budget.tone === "brake" ? "danger" : budget.tone === "warn" ? "warning" : "secondary"}>
                    {budget.label}
                  </Text>
                ) : (
                  <Text variant="footnote" tone="secondary">
                    No limit
                  </Text>
                )}
              </View>

              {budget ? (
                <View style={[styles.budgetTrack, { backgroundColor: colors.surfaceL3 }]}>
                  <View
                    style={[
                      styles.budgetFill,
                      {
                        width: `${budget.pct}%`,
                        backgroundColor: budget.tone === "brake" ? colors.danger : budget.tone === "warn" ? colors.warning : colors.done,
                      },
                    ]}
                  />
                </View>
              ) : null}

              <View style={{ flexDirection: "row", flexWrap: "wrap", gap: spacing.xs }}>
                {BUDGET_PRESETS.map((item) => (
                  <PickChip
                    key={item.key}
                    label={item.label}
                    selected={!customOpen && preset === item.key}
                    check
                    dim={savingSupervision}
                    accessibilityLabel={`Monthly limit ${item.label}`}
                    onPress={() => {
                      if (savingSupervision) return;
                      setCustomOpen(false);
                      setCustomDraft(item.cents != null ? (item.cents / 100).toFixed(2) : "");
                      onSelectBudgetPreset(item.cents);
                    }}
                  />
                ))}
                <PickChip
                  label="Custom"
                  selected={customOpen || preset === "custom"}
                  check
                  dim={savingSupervision}
                  accessibilityLabel="Custom monthly limit"
                  onPress={() => setCustomOpen(true)}
                />
              </View>

              {customOpen || preset === "custom" ? (
                <View style={{ flexDirection: "row", alignItems: "center", gap: spacing.xs }}>
                  <View style={{ flex: 1 }}>
                    <TextField
                      testID="teammate-custom-limit-input"
                      value={customDraft}
                      onChangeText={setCustomDraft}
                      placeholder="Amount in USD (e.g. 15)"
                      keyboardType="decimal-pad"
                      accessibilityLabel="Custom monthly limit in USD"
                    />
                  </View>
                  {customDirty ? <Button label="Save limit" loading={savingSupervision} onPress={submitCustomLimit} /> : null}
                </View>
              ) : null}
            </View>

            <View testID="teammate-pause-on-limit" style={styles.toggleRow}>
              <View style={styles.copy}>
                <Text weight="600">Pause & ask me if reached</Text>
                <Text variant="footnote" tone="secondary">
                  Pauses work and asks you directly when they hit their limit or get stuck.
                </Text>
              </View>
              <SettingsSwitch
                testID="teammate-pause-on-limit-switch"
                value={pauseOnLimit}
                disabled={savingSupervision}
                label="Pause and ask me if reached"
                onChange={onTogglePauseAndAsk}
              />
            </View>
          </SettingsCard>
        </Section>

        {agent.escalationNote || agent.reportsTo ? (
          <View style={{ paddingTop: spacing.sm, gap: spacing.xs }}>
            {agent.escalationNote ? (
              <Text variant="footnote" tone="warning">
                {agent.escalationNote}
              </Text>
            ) : null}
            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: spacing.xs }}>
              {agent.reportsTo ? (
                <Button label="Move to Home (work directly with me)" variant="secondary" loading={runningAction} onPress={onMoveToHome} />
              ) : null}
              {agent.escalationNote ? (
                <Button label="Mark resolved" variant="secondary" loading={runningAction} onPress={onResolveEscalation} />
              ) : null}
            </View>
          </View>
        ) : null}

        {supervisionError ? (
          <Text variant="footnote" tone="danger" style={{ paddingTop: spacing.xs }}>
            {supervisionError}
          </Text>
        ) : null}
      </View>

      {/* 4. Needs your OK & recent activity */}
      <View testID="teammate-needs-ok">
        <Section
          title="Needs your OK"
          count={agent.pendingApprovals > 0 ? agent.pendingApprovals : undefined}
          subtitle={
            agent.pendingApprovals > 0
              ? `${agent.pendingApprovals} ${agent.pendingApprovals === 1 ? "request is" : "requests are"} waiting for your OK right now.`
              : "No requests waiting right now. Sensitive actions always ask you first."
          }
        >
          {FIXED_CORE_KINDS.map((kind) => (
            <ListRow key={kind} title={kindName(kind)} subtitle="Always needs your OK" trailing={<Chip label="You" />} />
          ))}
          {!isMain
            ? CONFIGURABLE_KINDS.map((kind) => {
                const target = policyTarget(policies, kind);
                const selectedIds = target.mode === "external" ? target.approvers : [];
                return (
                  <View key={kind} style={{ padding: spacing.md, gap: spacing.xs }}>
                    <Text weight="600">{kindName(kind)}</Text>
                    <View style={{ flexDirection: "row", flexWrap: "wrap", gap: spacing.xs }}>
                      <PickChip
                        label="Ask me"
                        selected={target.mode === "owner"}
                        check
                        accessibilityLabel={`${kindName(kind)} asks me`}
                        onPress={() => onSetPolicyMode(kind, "owner")}
                      />
                      <PickChip
                        label="Allow"
                        selected={target.mode === "none"}
                        check
                        accessibilityLabel={`${kindName(kind)} allowed automatically`}
                        onPress={() => onSetPolicyMode(kind, "none")}
                      />
                      {allApprovers.map((approver) => (
                        <PickChip
                          key={approver.id}
                          label={approver.name}
                          selected={selectedIds.includes(approver.id)}
                          check
                          accessibilityLabel={`${kindName(kind)} approver ${approver.name}`}
                          onPress={() => onTogglePolicyApprover(kind, approver.id)}
                        />
                      ))}
                    </View>
                  </View>
                );
              })
            : null}
          {!isMain && policiesDirty ? (
            <View style={{ padding: spacing.md }}>
              <Button label="Save permissions" loading={savingPolicies} onPress={onSavePolicies} />
            </View>
          ) : null}
        </Section>
      </View>

      {!isMain ? (
        <Section
          title="Trusted senders"
          count={scopedRequesters.length}
          subtitle="People whose verified messages can skip routine approvals. Sensitive actions still ask you."
        >
          {scopedRequesters.length === 0 ? (
            <ListRow key="empty-req" title="None added yet" subtitle="Add a verified Slack, WhatsApp, or app sender for this teammate." />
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
                    disabled={savingRequesters}
                    accessibilityLabel={`Remove trusted sender ${row.requester}`}
                    onPress={() => onRemoveRequester(row)}
                  />
                }
              />
            ))
          )}
          {reqOpen ? (
            <View style={{ padding: spacing.md, gap: spacing.sm }}>
              <View style={{ flexDirection: "row", flexWrap: "wrap", gap: spacing.xs }}>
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
              <TextField value={reqLabel} onChangeText={setReqLabel} placeholder="Name" accessibilityLabel="Trusted sender name" />
              {reqKind === "slack" ? (
                <TextField
                  value={reqWorkspace}
                  onChangeText={setReqWorkspace}
                  placeholder="Slack workspace id (e.g. T0EXAMPLE)"
                  accessibilityLabel="Slack workspace id"
                  autoCapitalize="none"
                  autoCorrect={false}
                />
              ) : null}
              <TextField
                value={reqUser}
                onChangeText={setReqUser}
                placeholder="Verified user id (e.g. U0TRUSTED)"
                accessibilityLabel="Verified user id"
                autoCapitalize="none"
                autoCorrect={false}
              />
              <View style={{ flexDirection: "row", gap: spacing.sm, justifyContent: "flex-end" }}>
                <Button label="Cancel" variant="plain" onPress={() => setReqOpen(false)} />
                <Button
                  label="Add sender"
                  loading={savingRequesters}
                  disabled={!reqLabel.trim() || !reqUser.trim()}
                  onPress={submitRequester}
                />
              </View>
            </View>
          ) : (
            <View style={{ padding: spacing.md }}>
              <Button label="Add trusted sender" variant="secondary" icon="add-outline" onPress={() => setReqOpen(true)} />
            </View>
          )}
        </Section>
      ) : null}

      {/* 5. Progressive Disclosure: AI & Speed (Advanced) */}
      {aiSection}

      {mutationError ? (
        <Text variant="footnote" tone="danger">
          {mutationError}
        </Text>
      ) : null}
    </View>
  );
}

/** Unified teammate screen combining profile, "What they do", "Team & limits", approvals, and collapsed AI & Speed settings. */
export function AgentDetailScreen({ route, navigation }: RootScreenProps<"AgentDetail">) {
  const { id } = route.params;
  const { spacing } = useTheme();
  const stateQuery = useOpenSecondState();
  const agentQuery = useAgent(id);
  const approversQuery = useApprovers();
  const requestersQuery = useTrustedRequesters();
  const updateAgent = useUpdateAgent(id);
  const updateSupervision = useUpdateAgentSupervision(id);
  const supervisionAction = useAgentSupervisionAction(id);
  const replacePolicies = useReplaceAgentPolicies(id);
  const replaceRequesters = useReplaceTrustedRequesters();

  const [personaDraft, setPersonaDraft] = useState<string | null>(null);
  const [policiesDraft, setPoliciesDraft] = useState<Policy[] | null>(null);
  const [worksWithOpen, setWorksWithOpen] = useState(false);

  const pull = usePullRefresh(async () => {
    await Promise.all([agentQuery.refetch(), approversQuery.refetch(), requestersQuery.refetch(), stateQuery.refetch()]);
  });

  if (agentQuery.isPending || approversQuery.isPending || requestersQuery.isPending) return <Loading />;
  if (agentQuery.isError) {
    return <ErrorState message={agentQuery.error.message} onRetry={() => inBackground(agentQuery.refetch(), "AgentDetail: refetch")} />;
  }
  if (approversQuery.isError) {
    return (
      <ErrorState message={approversQuery.error.message} onRetry={() => inBackground(approversQuery.refetch(), "AgentDetail: approvers")} />
    );
  }
  if (requestersQuery.isError) {
    return (
      <ErrorState
        message={requestersQuery.error.message}
        onRetry={() => inBackground(requestersQuery.refetch(), "AgentDetail: requesters")}
      />
    );
  }

  const page = agentQuery.data;
  const allAgents = stateQuery.data?.agents ?? [];
  const tree = buildOrgTree(allAgents);
  const node = findNode(tree, id);
  const managerCandidates = node?.managerCandidates ?? allAgents.filter((a) => a.id !== id);
  const isMain = page.agent.id === "main";
  const policies = policiesDraft ?? page.policies;
  const allApprovers = approversQuery.data;
  const allRequesters = requestersQuery.data.requesters;
  const scopedRequesters = requestersForAgent(allRequesters, id);
  const vis = page.agent.visibilityMode ?? "auto";
  const esc = page.agent.escalationPolicy ?? "one_hop";
  const mutationError = updateAgent.error ?? replacePolicies.error ?? replaceRequesters.error;

  const savePersona = () => {
    const clean = (personaDraft ?? page.agent.persona ?? "").trim();
    updateAgent.mutate({ persona: clean ? clean : null }, { onSuccess: () => setPersonaDraft(null) });
  };

  const advancedExtras = (
    <SettingsCard inset={16}>
      <View style={{ padding: spacing.md, gap: spacing.xs }}>
        <Text weight="600">Where they appear</Text>
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: spacing.xs }}>
          {VISIBILITY_CHOICES.map((opt) => {
            const blocked = updateSupervision.isPending || (isMain && opt.mode === "team_drawer");
            return (
              <PickChip
                key={opt.mode}
                label={opt.label}
                selected={vis === opt.mode}
                check
                dim={blocked}
                accessibilityLabel={`Show ${page.agent.name} as ${opt.label}`}
                onPress={() => {
                  if (!blocked) updateSupervision.mutate({ visibilityMode: opt.mode });
                }}
              />
            );
          })}
        </View>
      </View>

      <View style={{ padding: spacing.md, gap: spacing.xs }}>
        <Text weight="600">When they need help</Text>
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: spacing.xs }}>
          {ESCALATION_CHOICES.map((opt) => (
            <PickChip
              key={opt.policy}
              label={opt.label}
              selected={esc === opt.policy}
              check
              dim={updateSupervision.isPending}
              accessibilityLabel={`Help routing ${opt.label}`}
              onPress={() => {
                if (!updateSupervision.isPending) updateSupervision.mutate({ escalationPolicy: opt.policy });
              }}
            />
          ))}
        </View>
      </View>

      <SettingsRow testID="teammate-agent-id-row" title="Agent ID" meta={page.agent.id} />
    </SettingsCard>
  );

  return (
    <Screen scroll {...pull}>
      <AgentDetailContent
        key={page.agent.id}
        agent={page.agent}
        allAgents={allAgents}
        policies={policies}
        policiesDirty={policiesDraft !== null}
        allApprovers={allApprovers}
        scopedRequesters={scopedRequesters}
        personaDraft={personaDraft}
        savingPersona={updateAgent.isPending}
        togglingEnabled={updateAgent.isPending}
        savingSupervision={updateSupervision.isPending}
        runningAction={supervisionAction.isPending}
        savingPolicies={replacePolicies.isPending}
        savingRequesters={replaceRequesters.isPending}
        supervisionError={(updateSupervision.error ?? supervisionAction.error)?.message ?? null}
        mutationError={mutationError?.message ?? null}
        onChangePersona={setPersonaDraft}
        onSavePersona={savePersona}
        onCancelPersona={() => setPersonaDraft(null)}
        onToggleEnabled={(next) => updateAgent.mutate({ enabled: next })}
        onOpenChat={() => openChat(navigation, { room: page.agent.room })}
        onPickWorksWith={() => setWorksWithOpen(true)}
        onSelectBudgetPreset={(cents) => updateSupervision.mutate({ budgetLimitCents: cents })}
        onTogglePauseAndAsk={(next) => updateSupervision.mutate(pauseAndAskMePatch(page.agent, next))}
        onMoveToHome={() => supervisionAction.mutate({ action: "takeover" })}
        onResolveEscalation={() => supervisionAction.mutate({ action: "resolve" })}
        onSetPolicyMode={(kind, mode) => setPoliciesDraft((prev) => setPolicyMode(prev ?? policies, kind, mode))}
        onTogglePolicyApprover={(kind, approverId) => setPoliciesDraft((prev) => togglePolicyApprover(prev ?? policies, kind, approverId))}
        onSavePolicies={() => replacePolicies.mutate({ policies }, { onSuccess: () => setPoliciesDraft(null) })}
        onAddRequester={(input) => {
          const next = upsertAgentRequester(allRequesters, { agent: id, ...input });
          replaceRequesters.mutate({ requesters: next });
        }}
        onRemoveRequester={(target) => {
          const next = removeAgentRequester(allRequesters, target);
          replaceRequesters.mutate({ requesters: next });
        }}
        aiSection={<AgentModelsSection agentId={page.agent.id} room={page.agent.room} collapsible advancedExtras={advancedExtras} />}
      />

      <ActionSheet
        visible={worksWithOpen}
        title={`Who does ${page.agent.name} work with?`}
        onClose={() => setWorksWithOpen(false)}
        actions={[
          {
            label: friendlyWorksWithOption(null),
            icon: page.agent.reportsTo == null ? "checkmark-circle" : undefined,
            onPress: () => {
              inBackground(updateSupervision.mutateAsync({ reportsTo: null }), "AgentDetail: works with owner");
              setWorksWithOpen(false);
            },
          },
          ...managerCandidates.map((cand) => ({
            label: friendlyWorksWithOption(cand.name),
            icon: page.agent.reportsTo === cand.id ? ("checkmark-circle" as const) : undefined,
            onPress: () => {
              inBackground(updateSupervision.mutateAsync({ reportsTo: cand.id }), "AgentDetail: works with teammate");
              setWorksWithOpen(false);
            },
          })),
        ]}
      />
    </Screen>
  );
}

function formatRequesterIdentity(row: TrustedRequester): string {
  if (row.channel_kind && row.workspace && row.user) return `${row.channel_kind} · ${row.workspace} / ${row.user}`;
  if (row.channel_kind && row.user) return `${row.channel_kind} · ${row.user}`;
  return "Saved sender";
}

const styles = StyleSheet.create({
  profileCard: { borderWidth: 1 },
  profileTop: { flexDirection: "row", alignItems: "center" },
  profileActions: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", borderTopWidth: 1 },
  statusSwitchWrap: { flexDirection: "row", alignItems: "center", gap: 10 },
  copy: { flex: 1, minWidth: 0, gap: 2 },
  nameRow: { flexDirection: "row", alignItems: "center", flexWrap: "wrap" },
  name: { flexShrink: 1 },
  dirtyActions: { flexDirection: "row", justifyContent: "flex-end", gap: 8 },
  limitHeader: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  budgetTrack: { height: 6, borderRadius: 3, overflow: "hidden" },
  budgetFill: { height: "100%", borderRadius: 3 },
  toggleRow: { flexDirection: "row", alignItems: "center", gap: 12, paddingHorizontal: 14, paddingVertical: 12 },
});
