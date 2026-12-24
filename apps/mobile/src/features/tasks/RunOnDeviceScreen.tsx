import { usePreventRemove } from "@react-navigation/native";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { ScrollView } from "react-native";
import type { ChatFile, ClaudeAccount } from "@/api";
import { Composer } from "@/features/chat/Composer";
import { placeableMachines } from "@/features/machines/machineNames";
import { isOlderServer } from "@/features/machines/machines";
import { inBackground } from "@/log";
import type { RootScreenProps } from "@/navigation/types";
import { api, prefsStore } from "@/services";
import { usePrefs } from "@/state/hooks";
import { useMachineSummary, useOpenSecondState, usePicker, useProviderPreferences } from "@/state/queries";
import { queryKeys } from "@/state/query";
import { useTheme } from "@/theme";
import {
  ActionSheet,
  EmptyState,
  ErrorState,
  KeyboardAvoider,
  ListRow,
  Loading,
  Screen,
  Section,
  Segmented,
  Text,
  TextField,
  Toggle,
} from "@/ui";
import { deviceModels, optionValue, type DeviceModel } from "@/features/ember/picker";
import { FolderBrowser } from "@/features/sessions/FolderBrowser";
import { accountLine, accountsFor, quickFolders, sessionFolder, sessionMachine, wantsBranches } from "@/features/sessions/newSession";
import { effortName, modelName, shortPath } from "@/features/sessions/sessionList";

type Picking = "machine" | "account" | "model" | "effort" | "branch" | null;

/** Up to this many machines show as a segmented control; more go in a sheet. */
const segmentedMachines = 3;

/**
 * Runs a task on one of your devices (ADR 0038): the machine, the folder (optionally a worktree), the account, model and
 * effort, then your first message. The run is attached to its task, so the task's page shows it; started with no task,
 * a new task is made for it in the room open now. Then the task opens.
 */
export function RunOnDeviceScreen({ navigation, route }: RootScreenProps<"RunOnDevice">) {
  const task = route.params?.task;
  const taskTitle = route.params?.title;
  const { spacing } = useTheme();
  const room = usePrefs((s) => s.room);
  const state = useOpenSecondState(room);
  // The machines are the server's (GET /api/machines), those it places work on, named as it names them.
  const machines = useMachineSummary(0);
  const offered = placeableMachines(machines.data);
  const [picked, setPicked] = useState<string | null>(null);
  const machine = sessionMachine(picked, offered) ?? "";
  const place = offered.find((m) => m.id === machine)?.name ?? machine;
  const [cwd, setCwd] = useState("");
  const [browsing, setBrowsing] = useState(false);
  const [worktree, setWorktree] = useState(false);
  const [existing, setExisting] = useState(false);
  const [branch, setBranch] = useState("");
  const [account, setAccount] = useState("");
  // The models are the room picker's on this device, each with its effort choices. The synced default tasks model
  // (else the first) is the default until one is picked.
  const picker = usePicker(room);
  const preferences = useProviderPreferences();
  const models: DeviceModel[] = deviceModels(picker.data, machine);
  const [pickedModel, setModel] = useState<string | null>(null);
  const defaultModelId = preferences.data?.defaultTasks?.model ?? preferences.data?.defaultChat?.model;
  const chosenModel = models.find((m) => m.id === (pickedModel ?? defaultModelId)) ?? models[0];
  const model = chosenModel?.id ?? "";
  // The effort is the model's own reasoning option: its choices, its default until one is picked; none, no effort sent.
  const reasoning = chosenModel?.reasoning;
  const [pickedEffort, setEffort] = useState<string | null>(null);
  const effort = reasoning ? optionValue(reasoning, pickedEffort === null ? [] : [{ id: reasoning.id, value: pickedEffort }]) : undefined;
  const [picking, setPicking] = useState<Picking>(null);
  const [text, setText] = useState("");
  const [opening, setOpening] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);

  const roots = useQuery({
    queryKey: queryKeys.folders(machine),
    queryFn: () => api.sessions.folders(machine, undefined),
    enabled: machine !== "",
  });
  const folder = sessionFolder(cwd, roots.data);
  const branches = useQuery({
    queryKey: queryKeys.branches(machine, folder),
    queryFn: () => api.sessions.branches(machine, folder),
    enabled: wantsBranches(worktree, existing, folder),
  });
  const accounts = accountsFor(state.data?.accounts ?? [], machine);
  const chosen: ClaudeAccount | undefined = accounts.find((a) => a.id === account);

  // Back while browsing folders leaves the browser, not the new session.
  usePreventRemove(browsing, () => setBrowsing(false));

  const switchMachine = (m: string) => {
    setPicked(m);
    setCwd("");
    setBranch("");
    setAccount("");
  };

  const open = async (first: string, files: ChatFile[]): Promise<boolean> => {
    setOpening(true);
    setProblem(null);
    try {
      const title = taskTitle ?? (first.trim().split("\n")[0] ?? "").slice(0, 60);
      const opened = await api.sessions.start({
        machine,
        cwd: folder,
        text: first,
        ...(model ? { model } : {}),
        ...(effort ? { effort } : {}),
        files,
        title,
        ...(account ? { account } : {}),
        ...(worktree ? { worktree: branch.trim() ? { branch: branch.trim() } : {} } : {}),
      });
      const sessionId = opened.id ?? "";
      const id = task ?? (await api.sessions.trackSession(sessionId, { room, title })).task;
      if (task != null) await api.sessions.moveToTask(sessionId, task);
      try {
        const detail = await api.threads.get(`task:${id}`);
        const threadRoom = detail.id;
        prefsStore.getState().setRoom(threadRoom);
        navigation.replace("Chat", { room: threadRoom });
      } catch {
        navigation.replace("Task", { id });
      }
      return true;
    } catch (cause) {
      setProblem(`Not opened: ${cause instanceof Error ? cause.message : "unknown"}`);
      setOpening(false);
      return false;
    }
  };

  if (machine === "") {
    if (machines.isPending) return <Loading label="Asking your devices…" />;
    if (isOlderServer(machines.error) || machines.data)
      return <EmptyState icon="hardware-chip-outline" title="No device to start on" message={noMachineText(machines.data !== undefined)} />;
    return (
      <ErrorState
        message={machines.error?.message ?? "Can't read your devices"}
        onRetry={() => inBackground(machines.refetch(), "RunOnDeviceScreen: refetch")}
      />
    );
  }

  if (browsing)
    return (
      <FolderBrowser
        machine={machine}
        place={place}
        start={roots.data?.documents ?? "~/Documents"}
        onPick={(p) => {
          setCwd(p);
          setBrowsing(false);
        }}
        onCancel={() => setBrowsing(false)}
      />
    );

  const sheet: { title: string; actions: { label: string; onPress: () => void }[] } | null =
    picking === "machine"
      ? { title: "Device", actions: offered.map((m) => ({ label: m.name, onPress: () => switchMachine(m.id) })) }
      : picking === "account"
        ? {
            title: "Claude account",
            actions: [
              { label: "Most room", onPress: () => setAccount("") },
              ...accounts.map((a) => ({ label: accountLine(a), onPress: () => setAccount(a.id) })),
            ],
          }
        : picking === "model"
          ? { title: "Model", actions: models.map((m) => ({ label: m.name, onPress: () => setModel(m.id) })) }
          : picking === "effort"
            ? {
                title: reasoning?.label ?? "Effort",
                actions: (reasoning?.choices ?? []).map((c) => ({ label: c.label, onPress: () => setEffort(c.value) })),
              }
            : picking === "branch"
              ? { title: "Branch", actions: (branches.data?.branches ?? []).map((b) => ({ label: b, onPress: () => setBranch(b) })) }
              : null;

  return (
    <Screen padded={false} edges={["bottom"]}>
      <KeyboardAvoider>
        <ScrollView contentContainerStyle={{ padding: spacing.lg, gap: spacing.lg }} keyboardShouldPersistTaps="handled">
          {offered.length <= segmentedMachines ? (
            <Segmented
              accessibilityLabel="Device"
              options={offered.map((m) => ({ value: m.id, label: m.name }))}
              value={machine}
              onChange={switchMachine}
            />
          ) : (
            <ListRow icon="hardware-chip-outline" title={place} subtitle="Device" onPress={() => setPicking("machine")} />
          )}
          <Section title="Folder">
            <ListRow
              icon="folder-open-outline"
              title={folder ? shortPath(folder) : roots.isError ? `The runner on ${place} didn't answer` : "Choose…"}
              subtitle="Browse or type a path"
              onPress={() => setBrowsing(true)}
            />
            {quickFolders(roots.data)
              .filter((f) => f.path !== folder)
              .map((f) => (
                <ListRow
                  key={f.path}
                  icon="folder-outline"
                  title={f.name}
                  subtitle={shortPath(f.path)}
                  onPress={() => setCwd(f.path)}
                  opens={false}
                />
              ))}
          </Section>
          <Section
            title="Git"
            footer={
              worktree ? "Its own checkout in a new git worktree; the folder's own stays as it is." : "It works in the folder itself."
            }
          >
            <Toggle label="Git worktree" value={worktree} onChange={setWorktree} />
            {worktree && (
              <>
                <Segmented
                  accessibilityLabel="Branch"
                  options={[
                    { value: "new", label: "New branch" },
                    { value: "existing", label: "Existing branch" },
                  ]}
                  value={existing ? "existing" : "new"}
                  onChange={(v) => {
                    setExisting(v === "existing");
                    setBranch("");
                  }}
                />
                {existing ? (
                  <ListRow icon="git-branch-outline" title={branch || "Choose a branch…"} onPress={() => setPicking("branch")} />
                ) : (
                  <TextField
                    value={branch}
                    onChangeText={setBranch}
                    placeholder="Branch name (optional)"
                    autoCapitalize="none"
                    autoCorrect={false}
                    accessibilityLabel="Branch name"
                  />
                )}
              </>
            )}
          </Section>
          <Section
            title="Claude"
            footer="Most room picks the account with the most left, and it moves to another by itself if that one runs out."
          >
            <ListRow
              icon="person-circle-outline"
              title={chosen ? accountLine(chosen) : "Most room"}
              subtitle="Account"
              onPress={() => setPicking("account")}
            />
            {models.length > 0 ? (
              <ListRow
                icon="sparkles-outline"
                title={modelName(model, models) ?? model}
                subtitle="Model"
                onPress={() => setPicking("model")}
              />
            ) : null}
            {reasoning && effort ? (
              <ListRow
                icon="speedometer-outline"
                title={effortName(effort, reasoning.choices)}
                subtitle={reasoning.label}
                onPress={() => setPicking("effort")}
              />
            ) : null}
          </Section>
          {problem && <Text tone="danger">{problem}</Text>}
        </ScrollView>
        <Composer
          text={text}
          setText={setText}
          placeholder={opening ? "Opening…" : "What should it do?"}
          dictation={state.data?.voice === true}
          onSend={open}
          disabled={opening || folder === "" || (worktree && existing && branch === "")}
        />
      </KeyboardAvoider>
      <ActionSheet visible={sheet !== null} title={sheet?.title} actions={sheet?.actions ?? []} onClose={() => setPicking(null)} />
    </Screen>
  );
}

/** Why there's nothing to pick: the server lists no machine it places work on, or doesn't list machines at all yet. */
const noMachineText = (listed: boolean): string =>
  listed
    ? "None of your devices takes new runs now. The Devices page says why."
    : "OpenSecond's server is on older code: it doesn't list its devices, so a run can't be started here yet.";
