import type { RouteKind } from "@/app/routes.ts";

/**
 * The pages that draw their own 60px header (`WarmPageHeader`, W3–W8): their tabs and actions live in it, so the shell's
 * header stays out of the way. Chat, Waiting for your yes and the rest keep the shell's.
 */
export const OWN_HEADER_ROUTES: ReadonlySet<RouteKind> = new Set<RouteKind>([
  "tasks",
  "task",
  "connections",
  "goals",
  "goal",
  "people",
  "person",
  "report",
  "memory",
  "teammates",
  "calendar",
  "diary",
  "note",
  "browser",
  "jobs",
  "scheduled",
  "machines",
  "settings",
  "appConnect",
  "appAccounts",
  "space",
]);
