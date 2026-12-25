import type { OpenSecondState, ProviderDriver } from "@/api";

export interface OpenSecondStatus {
  text: string;
  tone: "secondary" | "warning" | "danger";
}

export interface ActiveRuntimeStatus {
  driver?: ProviderDriver;
  used5h?: number | null;
  used7d?: number | null;
  limitedUntil?: string | null;
}

const percent = (x: number) => `${Math.round(x * 100)}%`;

/**
 * "Ready", "Working…", "Paused", "Ember Lite", with running jobs and a quota warning once 80% of a Claude window
 * is used. Reads the active Claude provider instance (`used5h`/`used7d` 0..100, `limitedUntil`) and suppresses quota
 * warnings for non-Claude drivers such as Gemini ACP.
 */
export function opensecondStatus(
  state: OpenSecondState | undefined,
  working: boolean,
  offline: boolean,
  runtime?: ActiveRuntimeStatus | null,
  now = Date.now(),
  lite?: { active: boolean; noInternet?: boolean; slowConnecting?: boolean },
): OpenSecondStatus {
  if (lite?.noInternet) return { text: "No internet", tone: "warning" };
  if (lite?.slowConnecting) return { text: "Slow connection…", tone: "warning" };
  if (lite?.active) return { text: "Ember Lite", tone: "secondary" };
  if (state === undefined) return { text: "Connecting…", tone: "secondary" };
  if (offline) return { text: "Offline", tone: "warning" };
  const jobs = (state.tasks ?? []).filter((t) => t.status === "running").length;
  const base = (!state.on ? "Paused" : working ? "Working…" : "Ready") + (jobs > 0 ? ` · ${jobs} job${jobs === 1 ? "" : "s"}` : "");

  if (runtime?.driver && runtime.driver !== "claude") {
    return { text: base, tone: "secondary" };
  }

  if (runtime) {
    const until = runtime.limitedUntil ? Date.parse(runtime.limitedUntil) : NaN;
    if (!Number.isNaN(until) && until > now) {
      const time = new Date(until).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
      return { text: `Out of quota until ${time}`, tone: "danger" };
    }
    const windows = (
      [
        ["5-hour", runtime.used5h != null ? runtime.used5h / 100 : 0],
        ["weekly", runtime.used7d != null ? runtime.used7d / 100 : 0],
      ] as const
    ).filter(([, used]) => used >= 0.8);
    const worst = windows.reduce<(typeof windows)[number] | null>((a, w) => (a === null || w[1] > a[1] ? w : a), null);
    if (worst) return { text: `${base} · ${percent(worst[1])} of ${worst[0]} used`, tone: worst[1] >= 0.95 ? "danger" : "warning" };
    return { text: base, tone: "secondary" };
  }

  const account = state.account;
  const until = account?.limitedUntil ? Date.parse(account.limitedUntil) : NaN;
  if (!Number.isNaN(until) && until > now) {
    const time = new Date(until).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
    return { text: `Out of quota until ${time}`, tone: "danger" };
  }
  const windows = (
    [
      ["5-hour", account?.used5h ?? 0],
      ["weekly", account?.used7d ?? 0],
    ] as const
  ).filter(([, used]) => used >= 0.8);
  const worst = windows.reduce<(typeof windows)[number] | null>((a, w) => (a === null || w[1] > a[1] ? w : a), null);
  if (worst) return { text: `${base} · ${percent(worst[1])} of ${worst[0]} used`, tone: worst[1] >= 0.95 ? "danger" : "warning" };
  return { text: base, tone: "secondary" };
}
