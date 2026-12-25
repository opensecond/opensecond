import { useLayoutEffect, useMemo, useState } from "react";
import { Linking, Pressable, View } from "react-native";
import { OWNER, taskKey } from "@/api";
import { OPENSECOND_DOWNLOAD_URL } from "@/config";
import { ConnectionPill } from "@/features/connection/ConnectionPill";
import { inBackground } from "@/log";
import type { RootScreenProps } from "@/navigation/types";
import { syncQueueStore } from "@/services";
import { selectActionGone } from "@/state/actions";
import { useActions, useConnection, useLite, usePrefs, useSession, useSyncQueue } from "@/state/hooks";
import { connectionDiagnosis } from "@/state/connection";
import { useOpenSecondState, useTasks } from "@/state/queries";
import type { QueuedCaptureItem } from "@/state/syncQueue";
import { useTheme } from "@/theme";
import { Button, EmptyState, ErrorState, Icon, Loading, Screen, Section, Text, TextField, usePullRefresh } from "@/ui";
import { isPersonal } from "./personal";
import { PersonalTasks, QuickAdd } from "./PersonalTasks";
import { TaskRow } from "./TaskRow";
import { useDebounced } from "./useDebounced";

/**
 * Your own tasks, and only yours: a Quick Add bar, then Today, Upcoming, Anytime and Done (PersonalTasks). Your ember's
 * work lives in its rooms' Threads; what waits on you has its own tab. The search finds any of your tasks,
 * done ones too.
 */
export function TasksScreen({ navigation }: RootScreenProps<"TaskList">) {
  const { colors, spacing } = useTheme();
  const state = useOpenSecondState();
  const pull = usePullRefresh(state.refetch);
  const diagnosis = useConnection(connectionDiagnosis);
  const noInternet = diagnosis === "offline_no_internet";
  const slowConnecting = diagnosis === "slow_connecting";
  const serverAsleep = diagnosis === "server_unreachable";
  const hasServer = useSession((s) => s.serverUrl !== null);
  const mobileFirstLite = useLite((s) => s.mobileFirstMode);
  const homeName = usePrefs((s) => s.homeDeviceName) ?? "Home";
  const queueItems = useSyncQueue((s) => s.items);
  const queuedTasks = useMemo(() => queueItems.filter((item) => item.kind === "task"), [queueItems]);
  const queueMode = !hasServer || noInternet || slowConnecting || serverAsleep;
  const [query, setQuery] = useState("");
  const [searching, setSearching] = useState(false);
  const search = useDebounced(query.trim(), 300);
  const gone = useActions(selectActionGone);

  useLayoutEffect(() => {
    navigation.setOptions({
      title: "Tasks",
      headerRight: () => (
        <Pressable
          onPress={() => {
            setSearching((on) => !on);
            setQuery("");
          }}
          hitSlop={12}
          accessibilityRole="button"
          accessibilityLabel="Find a task"
          style={{ paddingHorizontal: spacing.lg }}
        >
          <Icon name="search-outline" size={24} color={colors.text} />
        </Pressable>
      ),
    });
  }, [navigation, colors.text, spacing.lg]);

  if (!state.data) {
    if (slowConnecting) {
      return (
        <Screen scroll {...pull}>
          <ConnectionPill onRetry={hasServer ? () => inBackground(state.refetch(), "TasksScreen: refetch") : undefined} />
          <QuickAdd state={undefined} queueMode homeName={homeName} />
          {queuedTasks.length > 0 ? <QueuedTasksSection items={queuedTasks} hasServer={hasServer} homeName={homeName} /> : null}
          {queuedTasks.length === 0 ? (
            <EmptyState
              icon="refresh-outline"
              title="Slow connection"
              message={`Still reaching ${homeName}… Tasks you add stay saved here and sync as soon as the connection clears.`}
              action={
                <Button label="Try again" icon="refresh-outline" onPress={() => inBackground(state.refetch(), "TasksScreen: refetch")} />
              }
            />
          ) : null}
        </Screen>
      );
    }
    if (noInternet || mobileFirstLite || !hasServer || serverAsleep) {
      return (
        <Screen scroll {...pull}>
          <ConnectionPill onRetry={hasServer ? () => inBackground(state.refetch(), "TasksScreen: refetch") : undefined} />
          <QuickAdd state={undefined} queueMode homeName={homeName} />
          {queuedTasks.length > 0 ? <QueuedTasksSection items={queuedTasks} hasServer={hasServer} homeName={homeName} /> : null}
          {queuedTasks.length === 0 ? (
            <EmptyState
              icon={noInternet ? "cloud-offline-outline" : "checkbox-outline"}
              title={noInternet ? "No internet connection" : !hasServer ? "Capture tasks on your phone" : `${homeName} is asleep`}
              message={
                noInternet
                  ? "Your phone appears to be offline. Tasks you add stay saved here and sync automatically once internet returns."
                  : !hasServer
                    ? "Add tasks anytime. They stay saved on this phone and sync automatically once you link a computer."
                    : `Add tasks while ${homeName} sleeps. They sync automatically the moment ${homeName} wakes up.`
              }
              action={
                !hasServer && !noInternet ? (
                  <View style={{ gap: spacing.sm, width: "100%" }}>
                    <Button
                      label="Link a computer"
                      icon="qr-code-outline"
                      variant="secondary"
                      onPress={() => navigation.navigate("AddServer", { role: "server" })}
                      block
                    />
                    <Button
                      label="Download for computer"
                      variant="plain"
                      onPress={() => inBackground(Linking.openURL(OPENSECOND_DOWNLOAD_URL), "TasksScreen: download")}
                    />
                  </View>
                ) : undefined
              }
            />
          ) : null}
        </Screen>
      );
    }
    return (
      <Screen>
        {state.isError && (noInternet || serverAsleep) ? (
          <ErrorState
            message={noInternet ? "No internet connection" : `Can't reach ${homeName}`}
            onRetry={() => inBackground(state.refetch(), "TasksScreen: refetch")}
          />
        ) : (
          <Loading label="Reaching OpenSecond" />
        )}
      </Screen>
    );
  }
  return (
    <Screen scroll {...pull}>
      <ConnectionPill onRetry={hasServer ? () => inBackground(state.refetch(), "TasksScreen: refetch") : undefined} />
      {searching ? (
        <TextField
          value={query}
          onChangeText={setQuery}
          placeholder={`Find one of your tasks: ${taskKey(212)} or its title`}
          accessibilityLabel="Find a task"
          returnKeyType="search"
          autoCorrect={false}
          autoFocus
        />
      ) : null}
      {queuedTasks.length > 0 ? <QueuedTasksSection items={queuedTasks} hasServer={hasServer} homeName={homeName} /> : null}
      {search ? <Found query={search} /> : <PersonalTasks state={state.data} gone={gone} queueMode={queueMode} homeName={homeName} />}
    </Screen>
  );
}

/** A search over every one of your tasks, done and archived ones too, filtered by the server. */
export function Found({ query }: { query: string }) {
  const found = useTasks({ q: query, limit: 50, owner: OWNER });
  const gone = useActions(selectActionGone);
  const projects = useOpenSecondState().data?.projects;
  if (found.isPending) return <Loading />;
  if (found.isError)
    return <ErrorState message={found.error.message} onRetry={() => inBackground(found.refetch(), "TasksScreen: refetch")} />;
  const tasks = found.data.filter((t) => isPersonal(t) && !gone.has(t.id));
  if (tasks.length === 0) return <Text tone="secondary">No task matches “{query}”.</Text>;
  return (
    <Section title="Tasks">
      {tasks.map((t) => (
        <TaskRow key={t.id} task={t} project={projects?.find((p) => p.id === t.pid)?.name} />
      ))}
    </Section>
  );
}

function QueuedTasksSection({ items, hasServer, homeName }: { items: readonly QueuedCaptureItem[]; hasServer: boolean; homeName: string }) {
  const { colors, spacing } = useTheme();
  const hasFailed = items.some((item) => item.status === "failed");
  const destination = hasServer ? homeName : "your Home computer";
  return (
    <Section
      title={`Queued for ${destination}`}
      count={items.length}
      footer={
        hasServer
          ? `Stored safely on this phone and flushed automatically when ${homeName} wakes.`
          : "Stored safely on this phone until you link a Home computer."
      }
    >
      {items.map((item) => (
        <View
          key={item.id}
          style={{
            flexDirection: "row",
            alignItems: "center",
            gap: spacing.sm,
            paddingHorizontal: spacing.lg,
            paddingVertical: spacing.sm + 2,
          }}
        >
          <Icon
            name={item.status === "failed" ? "warning-outline" : "time-outline"}
            size={18}
            color={item.status === "failed" ? colors.danger : colors.warning}
          />
          <View style={{ flex: 1 }}>
            <Text variant="callout" numberOfLines={2}>
              {item.text}
            </Text>
            <Text variant="caption" tone={item.status === "failed" ? "danger" : "secondary"}>
              {item.status === "syncing"
                ? `Syncing to ${destination}…`
                : item.status === "failed"
                  ? (item.lastError ?? "Refused by server")
                  : hasServer
                    ? `Waiting for ${homeName}`
                    : "Waiting for Home computer"}
            </Text>
          </View>
          <Pressable
            onPress={() => syncQueueStore.getState().remove(item.id)}
            hitSlop={8}
            accessibilityRole="button"
            accessibilityLabel={`Remove queued task ${item.text}`}
          >
            <Icon name="close" size={16} color={colors.textTertiary} />
          </Pressable>
        </View>
      ))}
      {hasFailed ? (
        <View style={{ paddingHorizontal: spacing.lg, paddingVertical: spacing.sm }}>
          <Button
            label="Retry failed tasks"
            variant="secondary"
            onPress={() => inBackground(syncQueueStore.getState().retryFailed(), "TasksScreen: retryFailed")}
          />
        </View>
      ) : null}
    </Section>
  );
}
