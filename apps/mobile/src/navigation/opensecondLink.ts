import type { ClientKernel } from "@opensecond/client-kernel";
import { linkSchemes } from "@/config/constants";
import { mobileKernel } from "@/plugins/kernel";
import { teammateImportSlug } from "./teammateLink";

/**
 * An app link (opensecond://) as the screen it opens: a task, a project, a session, the browser,
 * the pending approvals or one request, the diary or a quick note, what waits on you, your apps, a shared teammate,
 * or a dynamically registered extension route alias.
 */
export type OpenSecondLink =
  | { screen: "Thread"; room: number }
  | { screen: "Task" | "Project" | "Approval"; id: number }
  | { screen: "Session"; id: string }
  | { screen: "Browser" }
  | { screen: "Approvals" }
  | { screen: "Diary" }
  | { screen: "QuickNote" }
  | { screen: "Waiting" }
  | { screen: "Apps" }
  | { screen: "ImportTeammate"; slug: string }
  | { screen: "ExtensionRoute"; routeId: string; title?: string; params?: Record<string, string> };

const numbered = { task: "Task", project: "Project", approval: "Approval" } as const;

/** Path under the app scheme used as Clerk's OAuth callback redirect (`opensecond://sso-callback`). */
export const SSO_CALLBACK_PATH = "sso-callback";

/** Redirect URL passed to Clerk's `useSSO().startSSOFlow`. */
export const SSO_REDIRECT_URL = `${linkSchemes[0]}${SSO_CALLBACK_PATH}`;

/** True when `url` is an OAuth callback intended for `expo-web-browser` / `expo-auth-session`, not screen navigation. */
export function isSsoCallbackUrl(url: string): boolean {
  const scheme = linkSchemes.find((s) => url.startsWith(s));
  if (scheme === undefined) return false;
  return /^sso-callback(?=$|[/?#])/i.test(url.slice(scheme.length));
}

/**
 * Resolves a deep-link path (with or without leading slash) against registered extension route
 * aliases on `kernel`, returning an `ExtensionRoute` target or `null` when unmatched.
 */
export function resolveExtensionAliasRoute(
  path: string,
  kernel: Pick<ClientKernel, "resolveRouteByAlias"> = mobileKernel,
): { routeId: string; title?: string; params?: Record<string, string> } | null {
  const trimmed = path.replace(/^\/+/, "");
  if (/^(sso-callback|pair)(?=$|[/?#])/i.test(trimmed)) return null;
  if (typeof kernel?.resolveRouteByAlias !== "function") return null;
  const aliasMatch = kernel.resolveRouteByAlias(trimmed);
  if (!aliasMatch) return null;
  const hasParams = Object.keys(aliasMatch.params).length > 0;
  return {
    routeId: aliasMatch.routeId,
    ...(aliasMatch.declaration.title ? { title: aliasMatch.declaration.title } : {}),
    ...(hasParams ? { params: { ...aliasMatch.params } } : {}),
  };
}

export function opensecondLink(url: string, kernel: Pick<ClientKernel, "resolveRouteByAlias"> = mobileKernel): OpenSecondLink | null {
  const scheme = linkSchemes.find((s) => url.startsWith(s));
  if (scheme === undefined) return null;
  const remainder = url.slice(scheme.length);
  if (isSsoCallbackUrl(url) || /^pair(?=$|[/?#])/i.test(remainder)) return null;
  const teammate = teammateImportSlug(url);
  if (teammate !== null) return { screen: "ImportTeammate", slug: teammate };
  const plain = /^(waiting|apps)\/?(?=$|[?#])/.exec(remainder);
  if (plain) return { screen: plain[1] === "apps" ? "Apps" : "Waiting" };
  // The kind ends at the path's end, a slash, a query or a fragment: `approvalsfoo` is no kind.
  const match = /^(thread|task|project|session|browser|approvals|approval|diary|note)(?=$|[/?#])(?:\/([^?#]+))?/.exec(remainder);
  if (match) {
    const [, kind, rest] = match;
    if (kind === "browser") return { screen: "Browser" };
    if (kind === "approvals") return rest ? null : { screen: "Approvals" };
    if (kind === "diary") return rest ? null : { screen: "Diary" };
    if (kind === "note") return rest ? null : { screen: "QuickNote" };
    if (!rest) return null;
    if (kind === "session") return { screen: "Session", id: decodeURIComponent(rest) };
    const id = Number(rest);
    if (kind === "thread") return Number.isInteger(id) && id > 0 ? { screen: "Thread", room: id } : null;
    return Number.isInteger(id) && id > 0 ? { screen: numbered[kind as keyof typeof numbered], id } : null;
  }
  const aliasRoute = resolveExtensionAliasRoute(remainder, kernel);
  if (aliasRoute) {
    return {
      screen: "ExtensionRoute",
      ...aliasRoute,
    };
  }
  return null;
}
