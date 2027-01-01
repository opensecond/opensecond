import type { OpenSecondState } from "@/api";
import type { PopsTo } from "./openChat";
import type { RootStackParamList } from "./types";

/** Resolves the task thread room id for `taskId` from explicit param or cached state. */
export function resolveThreadRoom(state: OpenSecondState | undefined, taskId: number, explicit?: number | null): number | null {
  if (explicit != null) return explicit;
  const fromIssue = state?.issues?.find((t) => t.id === taskId)?.threadRoom;
  if (fromIssue != null) return fromIssue;
  const fromList = state?.taskThreads?.find((t) => t.task === taskId)?.room;
  if (fromList != null) return fromList;
  const fromRoom = state?.rooms?.find((r) => r.task === taskId)?.id;
  return fromRoom ?? null;
}

export interface OpenRoomOptions {
  /** Push a new Chat entry onto the stack so left-edge swipe returns to the previous room. */
  push?: boolean;
  /** Replace the current route (for example Threads) so left-edge swipe returns to the screen beneath it. */
  replace?: boolean;
  /** Keep the raw session transcript view instead of redirecting to its linked thread. */
  transcript?: boolean;
}

/**
 * Resolves the linked thread room (and optional task id) for a runner/worker session id
 * from explicit session metadata or cached state (`sessions`, `mySessions`, `executions`, `issues`).
 */
export function resolveSessionThread(
  state: OpenSecondState | undefined,
  sessionId: string,
  explicit?: { threadRoom?: number | null; tasks?: readonly number[] | null },
): { threadRoom: number | null; taskId: number | null } {
  if (explicit?.threadRoom != null) {
    return { threadRoom: explicit.threadRoom, taskId: explicit.tasks?.[0] ?? null };
  }
  const all = [...(state?.sessions ?? []), ...(state?.mySessions ?? [])];
  const matchedSession = all.find((s) => s.id === sessionId);
  if (matchedSession) {
    const taskId = matchedSession.tasks?.[0] ?? explicit?.tasks?.[0] ?? null;
    if (matchedSession.threadRoom != null) return { threadRoom: matchedSession.threadRoom, taskId };
    if (taskId != null) return { threadRoom: resolveThreadRoom(state, taskId), taskId };
  }
  const explicitTask = explicit?.tasks?.[0] ?? null;
  if (explicitTask != null) {
    return { threadRoom: resolveThreadRoom(state, explicitTask), taskId: explicitTask };
  }
  const matchedExec = state?.executions?.find((e) => e.session === sessionId);
  if (matchedExec?.threadId != null) {
    return { threadRoom: matchedExec.threadId, taskId: matchedExec.task ?? null };
  }
  if (matchedExec?.task != null) {
    return { threadRoom: resolveThreadRoom(state, matchedExec.task), taskId: matchedExec.task };
  }
  const matchedIssue = state?.issues?.find((i) => i.live?.run?.session === sessionId);
  if (matchedIssue) {
    return { threadRoom: resolveThreadRoom(state, matchedIssue.id, matchedIssue.threadRoom), taskId: matchedIssue.id };
  }
  return { threadRoom: null, taskId: null };
}

/**
 * Opens a session via its unified Thread room whenever one exists, falling back to its Task
 * or the raw Session screen only when no linked thread room is available.
 */
export function openSessionThread(
  navigation: ThreadNavigator,
  setRoom: (room: number) => void,
  session: { id: string; title?: string; threadRoom?: number | null; tasks?: readonly number[] | null },
  state: OpenSecondState | undefined,
  options?: OpenRoomOptions,
): void {
  const resolved = resolveSessionThread(state, session.id, { threadRoom: session.threadRoom, tasks: session.tasks });
  if (resolved.threadRoom != null) {
    openRoom(navigation, setRoom, resolved.threadRoom, options);
    return;
  }
  if (resolved.taskId != null && !options?.transcript) {
    openTask(navigation, setRoom, resolved.taskId, null, options);
    return;
  }
  const sessionParams = {
    id: session.id,
    ...(session.title ? { title: session.title } : {}),
    ...(options?.transcript ? { transcript: true } : {}),
  };
  if (options?.replace && typeof navigation.replace === "function") {
    navigation.replace("Session", sessionParams);
    return;
  }
  navigation.navigate("Session", sessionParams);
}

/**
 * Opens a room's live thread: jumps straight into its thread conversation room when known,
 * falls back to the Task page only when no thread room exists, or opens a standalone Session.
 */
export function openRoomThread(
  navigation: ThreadNavigator,
  setRoom: (room: number) => void,
  thread: { id: string; task: number | null; session: string | null; title: string; threadRoom?: number | null },
  state: OpenSecondState | undefined,
  options?: OpenRoomOptions,
): void {
  if (thread.task != null && thread.id.startsWith("task:")) {
    openTask(navigation, setRoom, thread.task, thread.threadRoom ?? resolveThreadRoom(state, thread.task), options);
    return;
  }
  if (thread.session) {
    openSessionThread(navigation, setRoom, { id: thread.session, title: thread.title, threadRoom: thread.threadRoom }, state, options);
    return;
  }
  if (thread.threadRoom != null) {
    openRoom(navigation, setRoom, thread.threadRoom, options);
  }
}

/**
 * Navigation handle usable from both tab screens (`TabScreenProps`) and pushed stack screens (`RootScreenProps`
 * or `useNavigation()`): stack screens expose `popTo` and `push`, while tab screens fall back to `navigate("Chat", ...)`.
 */
export interface RoomNavigator {
  navigate(screen: "Chat", params: NonNullable<RootStackParamList["Chat"]>): void;
  navigate(screen: "ExtensionRoute", params: RootStackParamList["ExtensionRoute"]): void;
  popTo?: PopsTo["popTo"];
  push?: (screen: "Chat", params: NonNullable<RootStackParamList["Chat"]>) => void;
  replace?(screen: "Chat", params: NonNullable<RootStackParamList["Chat"]>): void;
  replace?(screen: "ExtensionRoute", params: RootStackParamList["ExtensionRoute"]): void;
}

/** Switches to `room` and opens its Chat screen, pushing when requested or popping pushed screens cleanly when `popTo` exists. */
export function openRoom(navigation: RoomNavigator, setRoom: (room: number) => void, room: number, options?: OpenRoomOptions): void {
  setRoom(room);
  if (options?.replace && typeof navigation.replace === "function") {
    navigation.replace("Chat", { room });
    return;
  }
  if (options?.push && typeof navigation.push === "function") {
    navigation.push("Chat", { room });
    return;
  }
  if (typeof navigation.popTo === "function") {
    navigation.popTo("Chat", { room });
    return;
  }
  navigation.navigate("Chat", { room });
}

/**
 * Opens a task seamlessly: jumps straight to its Slack-style thread when `threadRoom` is known,
 * or opens the task details page otherwise.
 */
export function openTask(
  navigation: RoomNavigator,
  setRoom: (room: number) => void,
  id: number,
  threadRoom?: number | null,
  options?: OpenRoomOptions,
): void {
  if (threadRoom != null) {
    openRoom(navigation, setRoom, threadRoom, options);
    return;
  }
  const routeParams: RootStackParamList["ExtensionRoute"] = {
    routeId: "tasks.detail",
    title: "Task",
    params: { id },
  };
  if (options?.replace && typeof navigation.replace === "function") {
    navigation.replace("ExtensionRoute", routeParams);
    return;
  }
  navigation.navigate("ExtensionRoute", routeParams);
}

export interface ThreadNavigator extends RoomNavigator {
  navigate(screen: "Chat", params: NonNullable<RootStackParamList["Chat"]>): void;
  navigate(screen: "ExtensionRoute", params: RootStackParamList["ExtensionRoute"]): void;
  navigate(screen: "Session", params: RootStackParamList["Session"]): void;
  replace?(screen: "Chat", params: NonNullable<RootStackParamList["Chat"]>): void;
  replace?(screen: "ExtensionRoute", params: RootStackParamList["ExtensionRoute"]): void;
  replace?(screen: "Session", params: RootStackParamList["Session"]): void;
}
