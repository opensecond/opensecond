import { useState } from "react";
import { View } from "react-native";
import type { ChannelKind, Policy, TrustedRequester } from "@/api";
import { kindName } from "@/features/approvals/model";
import { inBackground } from "@/log";
import type { RootScreenProps } from "@/navigation/types";
import {
  useAgent,
  useAgentSupervisionAction,
  useApprovers,
  useReplaceAgentPolicies,
  useReplaceTrustedRequesters,
  useTrustedRequesters,
  useUpdateAgent,
  useUpdateAgentSupervision,
} from "@/state/queries";
import { budgetGauge } from "@/features/team/model";
import { useTheme } from "@/theme";
import { Button, Chip, ErrorState, ListRow, Loading, PickChip, Screen, Section, Text, TextField, Toggle, usePullRefresh } from "@/ui";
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

const CHANNEL_KINDS: readonly ChannelKind[] = ["slack", "whatsapp", "app"];

/**
 * Detail editor for one agent: persona & enabled toggle (for configured agents), fixed-core & multi-approver policies,
 * and verified per-agent trusted requesters.
 */
export function AgentDetailScreen({ route }: RootScreenProps<"AgentDetail">) {
  const { id } = route.params;
  const { spacing } = useTheme();
  const agentQuery = useAgent(id);
  const approversQuery = useApprovers();
  const requestersQuery = useTrustedRequesters();
  const updateAgent = useUpdateAgent(id);
  const updateSupervision = useUpdateAgentSupervision(id);
  const supervisionAction = useAgentSupervisionAction(id);
  const replacePolicies = useReplaceAgentPolicies(id);
  const replaceRequesters = useReplaceTrustedRequesters();

  const [personaDraft, setPersonaDraft] = useState<string | null>(null);
  const [budgetDraft, setBudgetDraft] = useState<string | null>(null);
  const [enabledDraft, setEnabledDraft] = useState<boolean | null>(null);
  const [policiesDraft, setPoliciesDraft] = useState<Policy[] | null>(null);
  const [reqOpen, setReqOpen] = useState(false);
  const [reqLabel, setReqLabel] = useState("");
  const [reqKind, setReqKind] = useState<ChannelKind>("slack");
  const [reqWorkspace, setReqWorkspace] = useState("");
  const [reqUser, setReqUser] = useState("");

  const pull = usePullRefresh(async () => {
    await Promise.all([agentQuery.refetch(), approversQuery.refetch(), requestersQuery.refetch()]);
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
  const isMain = page.agent.id === "main";
  const persona = personaDraft ?? page.agent.persona ?? "";
  const enabled = enabledDraft ?? page.agent.enabled;
  const policies = policiesDraft ?? page.policies;
  const allApprovers = approversQuery.data;
  const allRequesters = requestersQuery.data.requesters;
  const scopedRequesters = requestersForAgent(allRequesters, id);
  const mutationError = updateAgent.error ?? replacePolicies.error ?? replaceRequesters.error;

  const saveAgent = () => {
    const clean = persona.trim();
    updateAgent.mutate(
      {
        persona: clean ? clean : null,
        enabled,
      },
      {
        onSuccess: () => {
          setPersonaDraft(null);
          setEnabledDraft(null);
        },
      },
    );
  };

  const addRequester = () => {
    if (!reqLabel.trim() || !reqUser.trim()) return;
    const next = upsertAgentRequester(allRequesters, {
      agent: id,
      requester: reqLabel,
      channelKind: reqKind,
      workspace: reqKind === "slack" ? reqWorkspace : undefined,
      user: reqUser,
    });
    replaceRequesters.mutate(
      { requesters: next },
      {
        onSuccess: () => {
          setReqOpen(false);
          setReqLabel("");
          setReqWorkspace("");
          setReqUser("");
        },
      },
    );
  };

  const removeRequester = (target: TrustedRequester) => {
    const next = removeAgentRequester(allRequesters, target);
    replaceRequesters.mutate({ requesters: next });
  };

  return (
    <Screen scroll {...pull}>
      <View style={{ gap: spacing.lg }}>
        <Section title={page.agent.name} subtitle={`Works for ${page.agent.principal} · id ${page.agent.id}`}>
          {isMain ? (
            <ListRow
              key="main-note"
              title="Default agent"
              subtitle="Keeps its system persona, owner-only policies, and full tool access."
            />
          ) : (
            <View style={{ padding: spacing.md, gap: spacing.sm }}>
              <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
                <Text>Enabled</Text>
                <Toggle value={enabled} onChange={setEnabledDraft} label="Agent enabled" />
              </View>
              <Text variant="footnote" tone="secondary">
                Persona
              </Text>
              <TextField
                value={persona}
                onChangeText={setPersonaDraft}
                multiline
                placeholder="System persona and instructions"
                accessibilityLabel="Agent persona"
              />
              <Button label="Save persona & status" loading={updateAgent.isPending} onPress={saveAgent} />
            </View>
          )}
        </Section>

        <AgentModelsSection agentId={page.agent.id} room={page.agent.room} />

        <Section
          title="Supervision & budget"
          subtitle={page.agent.reportsTo ? `Reports to ${page.agent.reportsTo}` : "Reports directly to Owner (Home)"}
        >
          <View style={{ padding: spacing.md, gap: spacing.sm }}>
            {(() => {
              const g = budgetGauge(page.agent);
              if (!g) return null;
              return (
                <Text variant="footnote" tone={g.tone === "brake" ? "danger" : g.tone === "warn" ? "warning" : "secondary"}>
                  Budget: {g.label}
                </Text>
              );
            })()}
            <TextField
              value={budgetDraft ?? (page.agent.budgetLimitCents != null ? (page.agent.budgetLimitCents / 100).toFixed(2) : "")}
              onChangeText={setBudgetDraft}
              placeholder="Uncapped (USD)"
              keyboardType="decimal-pad"
              accessibilityLabel="Budget cap in USD"
            />
            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: spacing.xs }}>
              <Button
                label="Save budget cap"
                loading={updateSupervision.isPending}
                onPress={() => {
                  const clean = (budgetDraft ?? "").trim();
                  if (!clean) {
                    updateSupervision.mutate({ budgetLimitCents: null }, { onSuccess: () => setBudgetDraft(null) });
                    return;
                  }
                  const parsed = Number(clean);
                  if (!Number.isFinite(parsed) || parsed < 0) return;
                  updateSupervision.mutate({ budgetLimitCents: Math.round(parsed * 100) }, { onSuccess: () => setBudgetDraft(null) });
                }}
              />
              {page.agent.reportsTo ? (
                <Button
                  label="Take over"
                  variant="secondary"
                  loading={supervisionAction.isPending}
                  onPress={() => supervisionAction.mutate({ action: "takeover" })}
                />
              ) : null}
            </View>
            {updateSupervision.error || supervisionAction.error ? (
              <Text variant="footnote" tone="danger">
                {(updateSupervision.error ?? supervisionAction.error)?.message}
              </Text>
            ) : null}
          </View>
        </Section>

        <Section
          title="Approval policies"
          footer="Fixed-core kinds (payments, secrets, credentials, account security, acting as you) always wait on you. Other kinds support you, none, or any of multiple external approvers."
        >
          {FIXED_CORE_KINDS.map((kind) => (
            <ListRow key={kind} title={kindName(kind)} subtitle="Fixed core · always owner-only" trailing={<Chip label="You" />} />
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
                        label="You"
                        selected={target.mode === "owner"}
                        check
                        accessibilityLabel={`${kindName(kind)} approved by You`}
                        onPress={() => setPoliciesDraft((prev) => setPolicyMode(prev ?? policies, kind, "owner"))}
                      />
                      <PickChip
                        label="None"
                        selected={target.mode === "none"}
                        check
                        accessibilityLabel={`${kindName(kind)} requires no approval`}
                        onPress={() => setPoliciesDraft((prev) => setPolicyMode(prev ?? policies, kind, "none"))}
                      />
                      {allApprovers.map((approver) => {
                        const picked = selectedIds.includes(approver.id);
                        return (
                          <PickChip
                            key={approver.id}
                            label={approver.name}
                            selected={picked}
                            check
                            accessibilityLabel={`${kindName(kind)} external approver ${approver.name}`}
                            onPress={() => setPoliciesDraft((prev) => togglePolicyApprover(prev ?? policies, kind, approver.id))}
                          />
                        );
                      })}
                    </View>
                  </View>
                );
              })
            : null}
          {!isMain ? (
            <View style={{ padding: spacing.md }}>
              <Button
                label="Save policies"
                loading={replacePolicies.isPending}
                onPress={() =>
                  replacePolicies.mutate(
                    { policies },
                    {
                      onSuccess: () => setPoliciesDraft(null),
                    },
                  )
                }
              />
            </View>
          ) : null}
        </Section>

        {!isMain ? (
          <Section
            title="Verified trusted requesters"
            count={scopedRequesters.length}
            footer="Bound strictly to server-verified inbound sender ids (never agent-forged text). Non-fixed-core steps skip redundant cards; fixed-core steps still ask you."
          >
            {scopedRequesters.length === 0 ? (
              <ListRow
                key="empty-req"
                title="None configured"
                subtitle="Add a verified Slack, WhatsApp, or app sender identity for this agent."
              />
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
                      disabled={replaceRequesters.isPending}
                      accessibilityLabel={`Remove trusted requester ${row.requester}`}
                      onPress={() => removeRequester(row)}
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
                <TextField
                  value={reqLabel}
                  onChangeText={setReqLabel}
                  placeholder="Display label"
                  accessibilityLabel="Trusted requester label"
                />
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
                    label="Add requester"
                    loading={replaceRequesters.isPending}
                    disabled={!reqLabel.trim() || !reqUser.trim()}
                    onPress={addRequester}
                  />
                </View>
              </View>
            ) : (
              <View style={{ padding: spacing.md }}>
                <Button label="Add verified trusted requester" variant="secondary" icon="add-outline" onPress={() => setReqOpen(true)} />
              </View>
            )}
          </Section>
        ) : null}

        {mutationError ? (
          <Text variant="footnote" tone="danger">
            {mutationError.message}
          </Text>
        ) : null}
      </View>
    </Screen>
  );
}

function formatRequesterIdentity(row: TrustedRequester): string {
  if (row.channel_kind && row.workspace && row.user) return `${row.channel_kind} · ${row.workspace} / ${row.user}`;
  if (row.channel_kind && row.user) return `${row.channel_kind} · ${row.user}`;
  return "Legacy display-name match";
}
