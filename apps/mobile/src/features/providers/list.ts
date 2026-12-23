/**
 * Settings › Providers: every provider instance on every device, filtered by device, each row with its badge, version,
 * login, switch and place in the failover order; a switch or a rename shows at once and goes back if the server refuses.
 */

import { ApiError, type ProviderInstance, type ProviderPatch, type ProvidersPage } from "@/api";

/** The device filter: every device, or one by name. */
export type DeviceFilter = "all" | (string & {});

/** One choice of the device filter. */
export interface DeviceChoice {
  value: DeviceFilter;
  label: string;
}

/** A device's name in words: the server's own is "Server". */
export function deviceLabel(device: string): string {
  return device === "server" ? "Server" : device;
}

/** An instance's key: its id is unique only on its device. */
export function instanceKey(instance: Pick<ProviderInstance, "device" | "id">): string {
  return `${instance.device}/${instance.id}`;
}

/** The filter's choices: All, then each device with instances, in the page's order. */
export function deviceChoices(page: ProvidersPage): DeviceChoice[] {
  const devices: string[] = [];
  for (const i of page.instances) if (!devices.includes(i.device)) devices.push(i.device);
  return [{ value: "all", label: "All" }, ...devices.map((d) => ({ value: d, label: deviceLabel(d) }))];
}

/** The filter in force: a device no longer listed (it went quiet, its last instance went) falls back to All. */
export function activeFilter(page: ProvidersPage, filter: DeviceFilter): DeviceFilter {
  return filter !== "all" && page.instances.some((i) => i.device === filter) ? filter : "all";
}

/** The instances the filter shows, in the page's order. */
export function filtered(page: ProvidersPage, filter: DeviceFilter): ProviderInstance[] {
  const active = activeFilter(page, filter);
  return active === "all" ? page.instances : page.instances.filter((i) => i.device === active);
}

/** "1st", "2nd", "3rd", "4th", "11th", "22nd". */
export function ordinal(n: number): string {
  const tens = n % 100;
  const suffix = tens >= 11 && tens <= 13 ? "th" : (({ 1: "st", 2: "nd", 3: "rd" } as Record<number, string>)[n % 10] ?? "th");
  return `${n}${suffix}`;
}

/** An instance's place in its device's failover order, 1 first; none when it has no order. */
export function failoverPlace(page: ProvidersPage, instance: ProviderInstance): number | undefined {
  if (instance.order === null || instance.order === undefined) return undefined;
  const numbered = page.instances
    .filter((i) => i.device === instance.device && i.order !== null && i.order !== undefined)
    .sort((a, b) => (a.order ?? 0) - (b.order ?? 0));
  const at = numbered.findIndex((i) => instanceKey(i) === instanceKey(instance));
  return at < 0 ? undefined : at + 1;
}

/** How an instance's login reads, and its tone. */
export interface AuthLook {
  label: string;
  tone: "done" | "warning" | "danger" | "muted";
}

/** Not installed, signed in (with its plan), not signed in, or not known. */
export function authLook(instance: ProviderInstance): AuthLook {
  const h = instance.health;
  if (!h.installed) return { label: "Not installed", tone: "danger" };
  const detail = h.authDetail?.trim();
  switch (h.auth) {
    case "authenticated":
      return { label: detail ? `Signed in · ${capitalised(detail)}` : "Signed in", tone: "done" };
    case "unauthenticated":
      return { label: detail ? `Not signed in · ${detail}` : "Not signed in", tone: "warning" };
    default:
      return { label: "Login unknown", tone: "muted" };
  }
}

const capitalised = (word: string) => word.charAt(0).toUpperCase() + word.slice(1);

/** The line under a row's label: its version, driver and device, and its place in the order. */
export function rowLine(page: ProvidersPage, instance: ProviderInstance): string {
  const place = failoverPlace(page, instance);
  return [
    instance.health.version ? `v${instance.health.version.replace(/^v/, "")}` : null,
    driverLabel(page, instance.driver),
    deviceLabel(instance.device),
    place !== undefined ? ordinal(place) : null,
  ]
    .filter(Boolean)
    .join(" · ");
}

/** A driver's name in words, from the server's descriptors; its id when it has none. */
export function driverLabel(page: Pick<ProvidersPage, "descriptors">, driver: string): string {
  return page.descriptors.find((d) => d.driver === driver)?.label ?? driver;
}

/** The newest `checkedAt` across the instances, in ms; none when none was checked. */
export function lastChecked(page: ProvidersPage): number | undefined {
  let newest: number | undefined;
  for (const i of page.instances) {
    const at = i.health.checkedAt ? Date.parse(i.health.checkedAt) : NaN;
    if (!Number.isNaN(at) && (newest === undefined || at > newest)) newest = at;
  }
  return newest;
}

/** "Checked just now" (under a minute), "Checked 1 min ago", "Checked 3 h ago"; "Not checked yet". */
export function checkedLine(checked: number | undefined, now: number): string {
  if (checked === undefined) return "Not checked yet";
  const s = Math.max(0, Math.floor((now - checked) / 1000));
  if (s < 60) return "Checked just now";
  const min = Math.floor(s / 60);
  if (min < 60) return `Checked ${min} min ago`;
  const h = Math.floor(min / 60);
  if (h < 48) return `Checked ${h} h ago`;
  return `Checked ${Math.floor(h / 24)} days ago`;
}

/** The notice for the devices that didn't answer; none when every one did. */
export function unreachableLine(page: ProvidersPage): string | null {
  const names = (page.unreachable ?? []).map(deviceLabel);
  if (names.length === 0) return null;
  const list = names.length === 1 ? names[0] : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
  return `${list} didn't answer: ${names.length === 1 ? "its" : "their"} providers aren't listed.`;
}

/** The page with one instance replaced by `next` (matched on device and id); the same page when it isn't there. */
export function replaceInstance(page: ProvidersPage, next: ProviderInstance): ProvidersPage {
  const key = instanceKey(next);
  if (!page.instances.some((i) => instanceKey(i) === key)) return page;
  return { ...page, instances: page.instances.map((i) => (instanceKey(i) === key ? next : i)) };
}

/** An instance with a patch applied, as the server would: `accent: ""` clears it. */
export function patched(instance: ProviderInstance, patch: ProviderPatch): ProviderInstance {
  const next: ProviderInstance = { ...instance };
  if (patch.enabled != null) next.enabled = patch.enabled;
  if (patch.label != null) next.label = patch.label;
  if (patch.accent !== undefined) next.accent = patch.accent === "" ? null : patch.accent;
  return next;
}

/** An optimistic change: the page to show now, and the instance as it was, to put back if the server refuses. */
export interface Optimistic {
  next: ProvidersPage;
  before?: ProviderInstance;
}

/** Shows `patch` on instance `device`/`id` at once. */
export function applyOptimistic(page: ProvidersPage, device: string, id: string, patch: ProviderPatch): Optimistic {
  const before = page.instances.find((i) => i.device === device && i.id === id);
  if (!before) return { next: page };
  return { next: replaceInstance(page, patched(before, patch)), before };
}

/**
 * Takes back a refused change: only the fields it changed go back to what they were, so another change made since
 * (another switch, on this instance or another) stays.
 */
export function rollback(page: ProvidersPage, before: ProviderInstance | undefined, patch: ProviderPatch): ProvidersPage {
  if (!before) return page;
  const now = page.instances.find((i) => instanceKey(i) === instanceKey(before));
  if (!now) return page;
  const back: ProviderInstance = { ...now };
  if (patch.enabled !== undefined) back.enabled = before.enabled;
  if (patch.label !== undefined) back.label = before.label;
  if (patch.accent !== undefined) back.accent = before.accent;
  return replaceInstance(page, back);
}

/** The sentence shown when a change is refused. */
export function refusedLine(instance: Pick<ProviderInstance, "label">, patch: ProviderPatch, reason: string): string {
  const what = patch.enabled !== undefined ? (patch.enabled ? "turn on" : "turn off") : patch.label !== undefined ? "rename" : "recolour";
  return `Couldn't ${what} ${instance.label}: ${reason}`;
}

/** A label the server takes: 1 to 60 characters, trimmed; null when it isn't one. */
export function validLabel(input: string): string | null {
  const label = input.trim();
  const length = [...label].length;
  return length >= 1 && length <= 60 ? label : null;
}

/** What a failed read says: an older Home without the providers list says so, anything else in the server's words. */
export function readError(error: Error): string {
  if (error instanceof ApiError && error.status === 404) return "This Home doesn't list providers yet. Update it to see them here.";
  return error.message;
}
