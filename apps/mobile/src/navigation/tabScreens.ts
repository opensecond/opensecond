import type { TabParamList } from "./types";

/**
 * The screens beside each other at the root, Home first. No tab bar draws them: Home's floating dock (Apps and Search)
 * and the headers move between them, and what waits on you is Home's Waiting pill, not a tab.
 */
export const TAB_SCREENS = ["Home", "Chat", "More"] as const satisfies readonly (keyof TabParamList)[];
