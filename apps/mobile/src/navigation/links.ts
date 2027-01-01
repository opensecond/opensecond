import type { ClientKernel } from "@opensecond/client-kernel";
import { useNavigation } from "@react-navigation/native";
import { useCallback } from "react";
import { Linking } from "react-native";
import type { OpenSecondState } from "@/api";
import { prefsStore } from "@/services";
import { queryClient, queryKeys } from "@/state/query";
import { openRoom, openSessionThread, openTask, resolveSessionThread, resolveThreadRoom, type ThreadNavigator } from "./openTask";
import { opensecondLink } from "./opensecondLink";

type LinkNavigator = ThreadNavigator & {
  navigate(screen: "Browser" | "Approvals" | "Diary" | "QuickNote" | "Waiting" | "Apps"): void;
  navigate(screen: "ImportTeammate", params: { slug: string }): void;
  navigate(screen: "Project" | "Approval" | "Task", params: { id: number }): void;
  navigate(screen: "ExtensionRoute", params: { routeId: string; title?: string; params?: Record<string, unknown> }): void;
};

export interface OpenLinkDeps {
  state: OpenSecondState | undefined;
  currentRoom: number;
  setRoom: (room: number) => void;
  openExternal?: (url: string) => void;
  kernel?: Pick<ClientKernel, "resolveRouteByAlias">;
}

/** Routes a parsed link through unified Thread resolution when possible, preserving graceful fallbacks. */
export function openAppLink(url: string, navigation: LinkNavigator, deps: OpenLinkDeps): void {
  const link = opensecondLink(url, deps.kernel);
  if (link === null) {
    if (deps.openExternal) deps.openExternal(url);
    else void Linking.openURL(url).catch(() => undefined);
    return;
  }
  if (link.screen === "Thread") {
    openRoom(navigation, deps.setRoom, link.room, link.room !== deps.currentRoom ? { push: true } : undefined);
    return;
  }
  if (link.screen === "Task") {
    const threadRoom = resolveThreadRoom(deps.state, link.id);
    openTask(navigation, deps.setRoom, link.id, threadRoom, threadRoom !== deps.currentRoom ? { push: true } : undefined);
    return;
  }
  if (link.screen === "Session") {
    const { threadRoom } = resolveSessionThread(deps.state, link.id);
    openSessionThread(navigation, deps.setRoom, { id: link.id }, deps.state, threadRoom !== deps.currentRoom ? { push: true } : undefined);
    return;
  }
  if (
    link.screen === "Browser" ||
    link.screen === "Approvals" ||
    link.screen === "Diary" ||
    link.screen === "QuickNote" ||
    link.screen === "Waiting" ||
    link.screen === "Apps"
  ) {
    navigation.navigate(link.screen);
    return;
  }
  if (link.screen === "ImportTeammate") {
    navigation.navigate("ImportTeammate", { slug: link.slug });
    return;
  }
  if (link.screen === "ExtensionRoute") {
    navigation.navigate("ExtensionRoute", {
      routeId: link.routeId,
      ...(link.title ? { title: link.title } : {}),
      ...(link.params ? { params: link.params } : {}),
    });
    return;
  }
  navigation.navigate(link.screen, { id: link.id });
}

/** Opens a link from a message: OpenSecond's own in the app (routing work items into Threads), anything else externally. */
export function useOpenLink(): (url: string) => void {
  const navigation = useNavigation();
  return useCallback(
    (url: string) => {
      const currentRoom = prefsStore.getState().room;
      const state =
        queryClient.getQueryData<OpenSecondState>(queryKeys.state(currentRoom)) ??
        queryClient.getQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }).find(([, v]) => v != null)?.[1];
      openAppLink(url, navigation, {
        state,
        currentRoom,
        setRoom: prefsStore.getState().setRoom,
      });
    },
    [navigation],
  );
}
