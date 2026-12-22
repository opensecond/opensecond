import { useState } from "react";
import { Alert, View } from "react-native";
import type { Agent, Approver, ApproverChange } from "@/api";
import { agentCaption } from "@/features/approvals/model";
import { inBackground } from "@/log";
import type { RootScreenProps } from "@/navigation/types";
import { useAgents, useApprovers, useCreateApprover, useDeleteApprover, useUpdateApprover } from "@/state/queries";
import { useTheme } from "@/theme";
import {
  Button,
  Chip,
  ErrorState,
  ListRow,
  Loading,
  Screen,
  Section,
  TeammateAvatar,
  Text,
  TextField,
  Toggle,
  castRoleFor,
  usePullRefresh,
} from "@/ui";

/**
 * Owner Settings -> Agents screen: lists every agent (tapping opens AgentDetail for persona, multi-approver policies,
 * and verified per-agent trusted requesters) and manages external approvers (name, Slack workspace, Slack user id,
 * signed approval links).
 */
export function AgentsScreen({ navigation }: RootScreenProps<"Agents">) {
  const { spacing } = useTheme();
  const agents = useAgents();
  const approvers = useApprovers();
  const createApprover = useCreateApprover();
  const updateApprover = useUpdateApprover();
  const deleteApprover = useDeleteApprover();

  const [formMode, setFormMode] = useState<"closed" | "create" | string>("closed");
  const [id, setId] = useState("");
  const [name, setName] = useState("");
  const [slackWorkspace, setSlackWorkspace] = useState("");
  const [slackUser, setSlackUser] = useState("");
  const [link, setLink] = useState(true);

  const pull = usePullRefresh(async () => {
    await Promise.all([agents.refetch(), approvers.refetch()]);
  });

  if (agents.isPending || approvers.isPending) return <Loading />;
  if (agents.isError) {
    return <ErrorState message={agents.error.message} onRetry={() => inBackground(agents.refetch(), "AgentsScreen: agents refetch")} />;
  }
  if (approvers.isError) {
    return (
      <ErrorState message={approvers.error.message} onRetry={() => inBackground(approvers.refetch(), "AgentsScreen: approvers refetch")} />
    );
  }

  const busy = createApprover.isPending || updateApprover.isPending || deleteApprover.isPending;
  const mutationError = createApprover.error ?? updateApprover.error ?? deleteApprover.error;

  const openCreate = () => {
    setFormMode("create");
    setId("");
    setName("");
    setSlackWorkspace("");
    setSlackUser("");
    setLink(true);
  };

  const openEdit = (approver: Approver) => {
    setFormMode(approver.id);
    setId(approver.id);
    setName(approver.name);
    setSlackWorkspace(approver.slackWorkspace ?? "");
    setSlackUser(approver.slackUser ?? "");
    setLink(approver.link);
  };

  const saveApprover = () => {
    const cleanName = name.trim();
    const cleanWs = slackWorkspace.trim() || null;
    const cleanUser = slackUser.trim() || null;
    if (formMode === "create") {
      const cleanId = id.trim();
      if (!cleanId || !cleanName) return;
      createApprover.mutate(
        {
          id: cleanId,
          name: cleanName,
          slackWorkspace: cleanWs,
          slackUser: cleanUser,
          link,
        },
        { onSuccess: () => setFormMode("closed") },
      );
      return;
    }
    const change: ApproverChange = {
      ...(cleanName ? { name: cleanName } : {}),
      slackWorkspace: cleanWs,
      slackUser: cleanUser,
      link,
    };
    updateApprover.mutate({ id: formMode, change }, { onSuccess: () => setFormMode("closed") });
  };

  const confirmDelete = (approver: Approver) => {
    Alert.alert("Remove external approver?", `${approver.name} cannot be removed while referenced by an agent policy.`, [
      { text: "Cancel", style: "cancel" },
      { text: "Remove", style: "destructive", onPress: () => deleteApprover.mutate(approver.id) },
    ]);
  };

  const openAgent = (agent: Agent) => {
    navigation.navigate("AgentDetail", { id: agent.id, name: agent.name });
  };

  return (
    <Screen scroll {...pull}>
      <View style={{ gap: spacing.lg }}>
        <ListRow
          icon="git-network-outline"
          title="Org chart & budgets"
          subtitle="Manage reporting lines, budget caps, visibility, and escalations"
          opens
          onPress={() => navigation.navigate("TeamDrawer")}
        />
        <Section
          title="Agents"
          count={agents.data.length}
          subtitle="Tap an agent to edit its persona, approval policies, and verified trusted requesters."
        >
          {agents.data.map((agent) => (
            <ListRow
              key={agent.id}
              leading={
                <TeammateAvatar
                  role={castRoleFor({ id: agent.id, name: agent.name, lead: agent.id === "main" })}
                  name={agent.name}
                  lead={agent.id === "main"}
                  size={36}
                />
              }
              title={agent.name}
              subtitle={agentCaption(agent, agent.id === "main" ? "Default" : "Configured")}
              trailing={agent.pendingApprovals > 0 ? <Chip label={`${agent.pendingApprovals} pending`} /> : undefined}
              onPress={() => openAgent(agent)}
            />
          ))}
        </Section>

        <Section
          title="External approvers"
          count={approvers.data.length}
          subtitle="Named approvers reusable across non-fixed-core single and multi-approver policies."
        >
          {approvers.data.length === 0 ? (
            <ListRow
              key="empty"
              title="None configured yet"
              subtitle="Add an external approver with a Slack workspace/user id or signed link."
            />
          ) : (
            approvers.data.map((approver) => (
              <ListRow
                key={approver.id}
                icon="shield-checkmark-outline"
                title={approver.name}
                subtitle={approverSubtitle(approver)}
                onPress={() => openEdit(approver)}
                trailing={
                  <Button
                    label="Remove"
                    variant="destructive"
                    disabled={busy}
                    accessibilityLabel={`Remove external approver ${approver.name}`}
                    onPress={() => confirmDelete(approver)}
                  />
                }
              />
            ))
          )}
        </Section>

        {mutationError ? (
          <Text variant="footnote" tone="danger">
            {mutationError.message}
          </Text>
        ) : null}

        {formMode === "closed" ? (
          <Button label="Add external approver" icon="add-outline" variant="secondary" onPress={openCreate} />
        ) : (
          <Section title={formMode === "create" ? "New external approver" : `Edit ${formMode}`}>
            <View style={{ padding: spacing.md, gap: spacing.sm }}>
              {formMode === "create" ? (
                <TextField
                  value={id}
                  onChangeText={setId}
                  placeholder="Approver id (e.g. finance-lead)"
                  accessibilityLabel="Approver id"
                  autoCapitalize="none"
                  autoCorrect={false}
                />
              ) : null}
              <TextField value={name} onChangeText={setName} placeholder="Display name" accessibilityLabel="Approver name" />
              <TextField
                value={slackWorkspace}
                onChangeText={setSlackWorkspace}
                placeholder="Slack workspace id (optional, e.g. T0EXAMPLE)"
                accessibilityLabel="Slack workspace id"
                autoCapitalize="none"
                autoCorrect={false}
              />
              <TextField
                value={slackUser}
                onChangeText={setSlackUser}
                placeholder="Slack user id (optional, e.g. U0APPROVER)"
                accessibilityLabel="Slack user id"
                autoCapitalize="none"
                autoCorrect={false}
              />
              <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
                <Text>Allow signed approval links</Text>
                <Toggle value={link} onChange={setLink} label="Allow signed approval links" />
              </View>
              <View style={{ flexDirection: "row", gap: spacing.sm, justifyContent: "flex-end" }}>
                <Button label="Cancel" variant="plain" onPress={() => setFormMode("closed")} />
                <Button
                  label="Save approver"
                  loading={busy}
                  disabled={!name.trim() || (formMode === "create" && !id.trim())}
                  onPress={saveApprover}
                />
              </View>
            </View>
          </Section>
        )}
      </View>
    </Screen>
  );
}

function approverSubtitle(approver: Approver): string {
  if (approver.slackWorkspace && approver.slackUser) {
    return `${approver.id} · Slack ${approver.slackWorkspace} / ${approver.slackUser}`;
  }
  return approver.link ? `${approver.id} · signed links` : approver.id;
}
