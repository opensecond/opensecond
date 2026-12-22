import type { RootStackParamList } from "./types";

/**
 * Where a room, or a draft for one, opens: the Chat screen on the root stack under screens pushed on top of it (the rooms
 * sheet, a task), as popTo's arguments. navigate("Chat") from Rooms would push a second Chat above it instead of closing
 * the sheet and updating the chat.
 */
export const chatTarget = (params: NonNullable<RootStackParamList["Chat"]>) => ["Chat", params] as const;

/** The navigation of a screen on the root stack, as far as opening the chat needs it. */
export interface PopsTo {
  popTo(name: "Chat", params: NonNullable<RootStackParamList["Chat"]>): void;
}

/** Shows the chat on that room (or with that draft) in place: screens above Chat close, and Tabs stays beneath it. */
export function openChat(navigation: PopsTo, params: NonNullable<RootStackParamList["Chat"]>): void {
  navigation.popTo(...chatTarget(params));
}

export type ChatBackAction = { kind: "goBack"; parentRoom?: number } | { kind: "openRoom"; room: number } | { kind: "home" };

/**
 * Decides what Chat's back action does: inside a thread it pops directly when the previous stack route is the thread's
 * parent room, otherwise opens the parent room explicitly; outside a thread it pops when possible, else returns Home.
 */
export function resolveChatBack(input: {
  threadParent: number | null;
  canGoBack: boolean;
  previousRoute?: { name: string; params?: unknown };
}): ChatBackAction {
  if (input.threadParent !== null) {
    const prevParams =
      input.previousRoute?.name === "Chat" && typeof input.previousRoute.params === "object" && input.previousRoute.params !== null
        ? (input.previousRoute.params as { room?: unknown })
        : undefined;
    if (input.canGoBack && prevParams?.room === input.threadParent) {
      return { kind: "goBack", parentRoom: input.threadParent };
    }
    return { kind: "openRoom", room: input.threadParent };
  }
  return input.canGoBack ? { kind: "goBack" } : { kind: "home" };
}
