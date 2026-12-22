import { useState } from "react";
import { Alert, View } from "react-native";
import type { Agent, Approver, ApproverChange } from "@/api";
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
import { friendlyStatus, friendlyWorksWithLine } from "./friendly";

/**
 * Owner Settings -> Teammates screen: lists every teammate (tapping opens the unified teammate profile & settings
 * screen) and manages additional approvers reusable across configurable permissions.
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
    Alert.alert("Remove approver?", `${approver.name} cannot be removed while used by a teammate permission.`, [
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
          icon="people-outline"
          title="Your team"
          subtitle="See who works with you and set monthly limits"
          opens
          onPress={() => navigation.navigate("TeamDrawer")}
        />
        <Section
          title="Teammates"
          count={agents.data.length}
          subtitle="Tap a teammate to update what they do, limits, and permissions."
          action={
            <Button label="Add teammate" icon="add-outline" variant="secondary" onPress={() => navigation.navigate("ImportTeammate")} />
          }
        >
          {agents.data.map((agent) => {
            const status = friendlyStatus(agent);
            return (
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
                subtitle={friendlyWorksWithLine(agent, agents.data)}
                trailing={<Chip label={status.label} tone={status.tone} />}
                onPress={() => openAgent(agent)}
              />
            );
          })}
        </Section>

        <Section title="Other approvers" count={approvers.data.length} subtitle="People who can approve requests for your teammates.">
          {approvers.data.length === 0 ? (
            <ListRow key="empty" title="None added yet" subtitle="Add someone who can approve requests via Slack or a signed link." />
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
                    accessibilityLabel={`Remove approver ${approver.name}`}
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
          <Button label="Add approver" icon="add-outline" variant="secondary" onPress={openCreate} />
        ) : (
          <Section title={formMode === "create" ? "New approver" : `Edit ${name || formMode}`}>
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
