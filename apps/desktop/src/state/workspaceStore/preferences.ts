import { getDesktopBridge } from "@/platform/bridge.ts";

/** Local persistence key for power-user expanded sidebar sections. */
const SIDEBAR_SHOW_ALL_KEY = "opensecond:sidebar-show-all";

function readShowAllSidebarSections(): boolean {
  try {
    if (typeof localStorage === "undefined") return false;
    return localStorage.getItem(SIDEBAR_SHOW_ALL_KEY) === "true";
  } catch {
    return false;
  }
}

function writeShowAllSidebarSections(value: boolean): void {
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(SIDEBAR_SHOW_ALL_KEY, value ? "true" : "false");
    }
  } catch {
    // Ignore storage unavailability in restricted contexts.
  }
}

/** Local persistence key for Developer Mode (the Lab and its math receipts); off unless turned on. */
const DEVELOPER_MODE_KEY = "opensecond:developer-mode";

/** Whether Developer Mode is on (only an explicit `"true"` turns it on). */
export function readDeveloperMode(): boolean {
  try {
    return typeof localStorage !== "undefined" && localStorage.getItem(DEVELOPER_MODE_KEY) === "true";
  } catch {
    return false;
  }
}

function writeDeveloperMode(value: boolean): void {
  try {
    if (typeof localStorage === "undefined") return;
    if (value) localStorage.setItem(DEVELOPER_MODE_KEY, "true");
    else localStorage.removeItem(DEVELOPER_MODE_KEY);
  } catch {
    // Ignore storage unavailability in restricted contexts.
  }
}

/** Local persistence key for the sidebar's open (260px) or rail (52px) state. */
const SIDEBAR_OPEN_KEY = "opensecond:sidebar-open";

/** Below this window width a fresh window opens with the sidebar as its 52px rail. */
export const SIDEBAR_RAIL_BREAKPOINT_PX = 1024;

/** The stored open/rail choice, else open on wide windows and the rail on narrow ones. */
export function readSidebarOpen(): boolean {
  try {
    const stored = typeof localStorage === "undefined" ? null : localStorage.getItem(SIDEBAR_OPEN_KEY);
    if (stored === "true" || stored === "false") return stored === "true";
  } catch {
    // Fall through to the width default.
  }
  return typeof window === "undefined" || window.innerWidth >= SIDEBAR_RAIL_BREAKPOINT_PX;
}

function writeSidebarOpen(value: boolean): void {
  try {
    if (typeof localStorage !== "undefined") localStorage.setItem(SIDEBAR_OPEN_KEY, value ? "true" : "false");
  } catch {
    // Ignore storage unavailability in restricted contexts.
  }
}

/** The server opened last is the one the app opens first on its next start. */
function rememberLastServer(serverUrl: string): void {
  try {
    getDesktopBridge()
      .credentials.setLastServer?.(serverUrl)
      .catch(() => undefined);
  } catch {
    // A bridge with no credentials (a test's, a preview's) keeps no last server.
  }
}

export { readShowAllSidebarSections, rememberLastServer, writeDeveloperMode, writeShowAllSidebarSections, writeSidebarOpen };
