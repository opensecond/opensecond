import type { RouteKind } from "@/app/routes.ts";

/**
 * The pages that draw their own 60px header (`WarmPageHeader` or extension own header): their tabs and actions live in it,
 * so the shell's header stays out of the way. Chat and the rest keep the shell's.
 */
export const OWN_HEADER_ROUTES: ReadonlySet<RouteKind> = new Set<RouteKind>([
  "connections",
  "people",
  "person",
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
  "extension",
]);
