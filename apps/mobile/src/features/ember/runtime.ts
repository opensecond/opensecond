import type {
  ModelSelection,
  PickerInstance,
  PickerPage,
  PickerPool,
  PoolView,
  PoolsPage,
  ProviderDescriptor,
  ProviderDriver,
  ProviderInstance,
  ProvidersPage,
  TargetBadge,
} from "@/api";

export type RuntimeTone = "normal" | "warning" | "danger";

export interface ActiveRuntime {
  selection: ModelSelection | null;
  pickerInstance?: PickerInstance;
  providerInstance?: ProviderInstance;
  pool?: PoolView;
  pickerPool?: PickerPool;
  descriptor?: ProviderDescriptor;
  driver?: ProviderDriver;
  supportsUsage: boolean;
  available: boolean;
  used5h?: number;
  used7d?: number;
  limitedUntil?: string | null;
  limitedWhy?: string | null;
  label?: string;
  modelLabel?: string;
  modelShortLabel?: string;
}

export interface RuntimeSummary {
  targetLabel: string;
  modelLabel: string;
  providerLabel?: string;
  poolLabel?: string;
  own: boolean;
  tone: RuntimeTone;
  offline: boolean;
  limited: boolean;
  showMeters: boolean;
  used5h?: number;
  used7d?: number;
  accessibilityLabel: string;
}

export function isOfflineTarget(target: TargetBadge | null | undefined): boolean {
  return Boolean(target?.machine && !target.online);
}

export function driverSupportsUsage(driver: ProviderDriver | null | undefined): boolean {
  return driver === "claude";
}

export function isProviderLimited(limitedUntil: string | null | undefined, now = Date.now()): boolean {
  if (!limitedUntil) return false;
  const at = Date.parse(limitedUntil);
  return !Number.isNaN(at) && at > now;
}

export function meterFillColor(used: number | null | undefined): "success" | "warning" | "danger" {
  const pct = used ?? 0;
  if (pct > 90) return "danger";
  if (pct > 70) return "warning";
  return "success";
}

export function formatResetTime(ts: string | null | undefined, now = Date.now()): string {
  if (!ts) return "";
  const at = Date.parse(ts);
  if (Number.isNaN(at) || at <= now) return "";
  const date = new Date(at);
  const nowDate = new Date(now);
  const sameDay =
    date.getFullYear() === nowDate.getFullYear() && date.getMonth() === nowDate.getMonth() && date.getDate() === nowDate.getDate();
  const time = date.toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" }).toLowerCase();
  if (sameDay) return `resets ${time}`;
  const weekday = date.toLocaleDateString("en-US", { weekday: "short" });
  return `resets ${weekday} ${time}`;
}

export function formatLimitedUntil(ts: string | null | undefined, now = Date.now()): string | null {
  if (!ts) return null;
  const at = Date.parse(ts);
  if (Number.isNaN(at) || at <= now) return null;
  const time = new Date(at).toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" }).toLowerCase();
  return `out until ${time}`;
}

function findPoolForSelection(instanceId: string | undefined, pools: readonly PoolView[] | undefined): PoolView | undefined {
  if (!instanceId || !pools?.length) return undefined;
  return pools.find((p) => p.id === instanceId) ?? pools.find((p) => p.members.some((m) => m.instanceId === instanceId));
}

function findPickerPoolForSelection(instanceId: string | undefined, pools: readonly PickerPool[] | undefined): PickerPool | undefined {
  if (!instanceId || !pools?.length) return undefined;
  return (
    pools.find((p) => p.id === instanceId) ??
    pools.find((p) => p.activeInstanceId === instanceId) ??
    pools.find((p) => (p.memberIds ?? []).includes(instanceId))
  );
}

function pickProviderInstance(
  id: string | undefined,
  instances: readonly ProviderInstance[] | undefined,
  preferredDevice?: string | null,
): ProviderInstance | undefined {
  if (!id || !instances?.length) return undefined;
  if (preferredDevice) {
    const exact = instances.find((i) => i.id === id && i.device === preferredDevice);
    if (exact) return exact;
  }
  return instances.find((i) => i.id === id);
}

export function resolveActiveRuntime(
  picker?: PickerPage | null,
  providers?: ProvidersPage | null,
  pools?: PoolsPage | null,
  target?: TargetBadge | null,
): ActiveRuntime | null {
  const selection = picker?.selection ?? null;
  const pickerPool = findPickerPoolForSelection(selection?.instanceId, picker?.pools);
  const pool = findPoolForSelection(selection?.instanceId, pools?.pools);

  const directInstanceId = selection?.instanceId;
  const poolResolvedId =
    pickerPool?.activeInstanceId ??
    pool?.members.find((m) => m.enabled && m.canWork)?.instanceId ??
    pool?.members[0]?.instanceId ??
    pickerPool?.memberIds?.[0];

  const preferredDevice = target?.machine ?? pool?.device ?? pickerPool?.device ?? null;
  const pickerInstance = picker?.instances.find((i) => i.id === directInstanceId) ?? picker?.instances.find((i) => i.id === poolResolvedId);
  const resolvedId = pickerInstance?.id ?? directInstanceId ?? poolResolvedId;
  const providerInstance = pickProviderInstance(resolvedId, providers?.instances, preferredDevice);

  if (!selection && !pickerInstance && !providerInstance && !pool && !pickerPool) {
    return null;
  }

  const pickerModel = pickerInstance?.models.find((m) => m.id === selection?.model);
  const driver = providerInstance?.driver ?? pickerInstance?.driver ?? pickerPool?.driver ?? undefined;
  const descriptor = driver ? providers?.descriptors.find((d) => d.driver === driver) : undefined;
  const supportsUsage = driverSupportsUsage(driver);

  const available = pickerInstance
    ? pickerInstance.available
    : providerInstance
      ? providerInstance.enabled && providerInstance.health?.auth !== "unauthenticated"
      : true;

  return {
    selection,
    pickerInstance,
    providerInstance,
    pool,
    pickerPool,
    descriptor,
    driver,
    supportsUsage,
    available,
    used5h: supportsUsage ? (providerInstance?.used5h ?? undefined) : undefined,
    used7d: supportsUsage ? (providerInstance?.used7d ?? undefined) : undefined,
    limitedUntil: providerInstance?.limitedUntil,
    limitedWhy: providerInstance?.limitedWhy,
    label: providerInstance?.label ?? pickerInstance?.label ?? descriptor?.label,
    modelLabel: pickerModel?.name ?? pickerModel?.shortName ?? selection?.model,
    modelShortLabel: pickerModel?.shortName ?? selection?.model,
  };
}

export function summarizeRuntime(
  picker: PickerPage | null | undefined,
  providers: ProvidersPage | null | undefined,
  pools: PoolsPage | null | undefined,
  target: TargetBadge | null | undefined,
  now = Date.now(),
): RuntimeSummary | null {
  const active = resolveActiveRuntime(picker, providers, pools, target);
  if (!active && !target && !picker) return null;

  const offline = isOfflineTarget(target);
  const limited = active ? isProviderLimited(active.limitedUntil, now) : false;
  const showMeters = Boolean(active?.supportsUsage && (active.used5h != null || active.used7d != null || limited));

  const used5h = showMeters ? active?.used5h : undefined;
  const used7d = showMeters ? active?.used7d : undefined;
  const danger = limited || (used5h !== undefined && used5h > 90) || (used7d !== undefined && used7d > 90);
  const warning = offline || active?.available === false || (used5h !== undefined && used5h >= 75);

  const tone: RuntimeTone = danger ? "danger" : warning ? "warning" : "normal";
  const targetLabel = target?.label ?? "Server";
  const modelLabel = active?.modelLabel ?? active?.label ?? "Default model";
  const providerLabel = active?.label;
  const poolLabel = active?.pool?.label ?? active?.pickerPool?.label;
  const own = Boolean(target?.own);

  const parts = [
    offline ? `${targetLabel} (offline)` : targetLabel,
    active?.available === false ? `${modelLabel} (unavailable)` : modelLabel,
  ];
  if (poolLabel) {
    parts.push(`pool ${poolLabel}`);
  }
  if (providerLabel) {
    if (showMeters) {
      parts.push(
        limited ? `${providerLabel}, limited` : `${providerLabel}, 5h ${Math.round(used5h ?? 0)}%, 7d ${Math.round(used7d ?? 0)}%`,
      );
    } else {
      parts.push(providerLabel);
    }
  }
  if (own) parts.push("channel override");

  return {
    targetLabel,
    modelLabel,
    providerLabel,
    poolLabel,
    own,
    tone,
    offline,
    limited,
    showMeters,
    used5h,
    used7d,
    accessibilityLabel: parts.join(" · "),
  };
}
