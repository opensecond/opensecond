import type { TabParamList } from "./types";

/**
 * The root screens inside Tabs: Chats (`Home`) and `You`. The floating bottom bar holds both tabs with the owner's
 * main agent shortcut between them. `Chat` and detail screens are pushed on the root stack above Tabs so left-edge
 * swipe-back and Back return cleanly to whichever tab was open (and hide the bar while inside a chat).
 */
export const TAB_SCREENS = ["Home", "You"] as const satisfies readonly (keyof TabParamList)[];
