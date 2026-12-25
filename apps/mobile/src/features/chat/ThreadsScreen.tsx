import { useCallback, useMemo } from "react";
import type { Live } from "@/api";
import { mainRoom } from "@/config";
import { agentsByRoom, visible } from "@/features/approvals/model";
import { chatTitle, customEmberName, emberName } from "@/features/ember/name";
import { openRoomThread } from "@/navigation/openTask";
import type { RootScreenProps } from "@/navigation/types";
import { prefsStore, roomSyncStore } from "@/services";
import { selectActionGone } from "@/state/actions";
import { useActions, useChat, useLive, useLiveTurns } from "@/state/hooks";
import { liveLine } from "@/state/live";
import { useOpenSecondState } from "@/state/queries";
import { assistantName, rosterName, rosterOf } from "./channels";
import { isIssuesChannel } from "./issuesChannel";
import { liveAgentLabel } from "./liveAgents";
import { ISSUES_THREAD_GROUPS, listedSpaceIssues, listedThreads, type ListedThread } from "./roomThreads";
import { chatFiles, discussion, pinnedChips } from "./threadsContext";
import { ThreadsPage } from "./ThreadsView";

/** A room's Threads & Context pushed on the root stack so native iOS left-edge swipe-back returns to the chat. */
export function ThreadsScreen({ route, navigation }: RootScreenProps<"Threads">) {
  const { room, initialTab, mode } = route.params;
  const state = useOpenSecondState(room);
  const data = state.data;
  const gone = useActions(selectActionGone);
  const here = data !== undefined && (data.room === null || data.room === undefined || data.room === room);
  const chat = useChat((s) => s.chats[room]);
  const thread = here ? (data?.thread ?? null) : null;
  const current = data?.rooms?.find((r) => r.id === room);
  const issuesMode = mode === "issues" || (!thread && isIssuesChannel(current));
  const agent = useMemo(() => agentsByRoom(data?.agents).get(room), [data?.agents, room]);
  const assistant = assistantName(data);
  const noticer = agent ? visible(agent.name) : emberName(data);
  const name = thread
    ? (data?.issues?.find((t) => t.id === thread.task)?.title ?? current?.name ?? "Thread")
    : chatTitle({ main: room === mainRoom, name: current?.name }, agent ? visible(agent.name) : undefined, customEmberName(data));
  const threads = useMemo(
    () => (thread || !here ? [] : issuesMode ? listedSpaceIssues(data, current?.space ?? null, gone) : listedThreads(data, room)),
    [thread, here, issuesMode, data, current?.space, gone, room],
  );
  const live = useLive((s) => liveLine(s, room, here ? data?.live : null));
  const liveTurnsHere = useLiveTurns(room, here ? data?.live : null);
  const roomContext = here ? (data?.roomContext ?? live?.context ?? null) : null;
  const roster = useMemo(() => rosterOf(current, agent?.id), [current, agent?.id]);
  const agentNames = useMemo(
    () => ({ assistant, ownAgent: agent?.id ?? null, agents: data?.agents, roster }),
    [assistant, agent?.id, data?.agents, roster],
  );
  const laneAgent = useCallback((lane: Live) => liveAgentLabel(lane, agentNames), [agentNames]);
  const pinned = useMemo(() => (here ? (data?.pinned ?? []) : []), [here, data?.pinned]);
  const contextPinned = useMemo(() => pinnedChips(pinned), [pinned]);
  const contextFiles = useMemo(() => chatFiles(chat, noticer), [chat, noticer]);
  const discussing = useMemo(
    () =>
      discussion(
        liveTurnsHere.map((l) => ({ text: l.text, doing: l.doing ?? null })),
        laneAgent,
      ),
    [liveTurnsHere, laneAgent],
  );

  const onOpenThread = useCallback(
    (t: ListedThread) => {
      if (t.threadRoom === room) {
        navigation.goBack();
        return;
      }
      if (issuesMode && t.threadRoom == null) {
        navigation.navigate("Chat", { room, draft: `How is ${t.key}?` });
        return;
      }
      openRoomThread(navigation, prefsStore.getState().setRoom, t, data, { replace: true });
    },
    [data, issuesMode, navigation, room],
  );

  const onJumpPinned = useCallback(
    (id: number) => {
      roomSyncStore.getState().requestJumpToMessage(room, id);
      navigation.goBack();
    },
    [navigation, room],
  );

  return (
    <ThreadsPage
      onClose={() => navigation.goBack()}
      threads={thread ? null : threads}
      initialTab={issuesMode ? "threads" : initialTab}
      titleOverride={issuesMode ? "All issues" : undefined}
      groups={issuesMode ? ISSUES_THREAD_GROUPS : undefined}
      emptyMessage={issuesMode ? "No open issues yet." : undefined}
      searchPlaceholder={issuesMode ? "Search issues" : undefined}
      usage={roomContext}
      agents={roster.map((a) => rosterName(a, data?.agents, assistant))}
      onOpenThread={onOpenThread}
      roomName={current?.name ?? name}
      pinned={contextPinned}
      onJumpPinned={onJumpPinned}
      files={contextFiles}
      onOpenFile={(f) => navigation.navigate("File", { path: f.file.url, name: f.file.name, kind: f.file.kind })}
      discussing={discussing}
    />
  );
}
