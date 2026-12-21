import { useWorkspace } from "./WorkspaceContext.tsx";
import { isW1Demo } from "./w1Fixtures.ts";

/** True when the browser preview was opened as the approved frames (`?demo=1`, `?demo=w1…`). */
export function warmDemoFromUrl(): boolean {
  if (typeof window === "undefined") return false;
  return isW1Demo(new URLSearchParams(window.location.search).get("demo"));
}

/**
 * The W3–W8 pages show the approved frames' own people and numbers (Alex, Maya Patel, Northstar, Calico, Toronto, USD)
 * only in the browser preview opened with `?demo=1`. A real workspace always shows its own data.
 */
export function useWarmDemo(): boolean {
  const preview = useWorkspace((s) => s.connectionMode === "preview");
  return preview && warmDemoFromUrl();
}
