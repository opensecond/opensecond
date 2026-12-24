import type { TabParamList } from "./types";

/**
 * The root screen inside Tabs, Home first. No tab bar draws it: Home's floating dock (Apps and Search) and the headers
 * move between views, and what waits on you is Home's Waiting pill, not a tab. Chat and More (Profile) are pushed on the
 * root stack above Tabs so iOS left-edge swipe-back returns to Home (or the parent room from inside a thread).
 */
export const TAB_SCREENS = ["Home"] as const satisfies readonly (keyof TabParamList)[];
