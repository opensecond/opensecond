import { createContext } from "react";
import type { TabParamList } from "./types";

export type TabScrollTopRegistry = (tab: keyof TabParamList, handler: (() => void) | null) => void;

/** Lets each tab screen register a scroll-to-top handler invoked when its active tab is tapped again. */
export const TabScrollTopContext = createContext<TabScrollTopRegistry>(() => undefined);
