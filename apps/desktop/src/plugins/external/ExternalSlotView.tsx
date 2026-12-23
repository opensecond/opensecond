import { useCallback, useEffect, useState } from "react";
import type {
  ExternalProxyMethod,
  ExternalSlotBadge,
  ExternalSlotBlock,
  ExternalSlotListItem,
  ExternalSlotMetric,
  ExternalSlotPayload,
  ExternalSlotTone,
} from "@/api/types.ts";
import { Badge, type BadgeTone, Button, Card, CardBody, CardDescription, CardHeader, CardTitle, cn } from "@/design-system/index.ts";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

const MAX_STR = 2000;
const TONES = new Set<ExternalSlotTone>(["neutral", "accent", "success", "warning", "danger"]);
const METHODS = new Set<ExternalProxyMethod>(["GET", "POST", "PUT", "PATCH", "DELETE"]);
const BOX_CLS = "rounded-[var(--eh-radius-md)] border";

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const str = (v: unknown, max = MAX_STR): string | null => (typeof v === "string" && v.length <= max ? v : null);
const optStr = (v: unknown): string | null | undefined => (v === undefined || v === null ? null : (str(v) ?? undefined));
const tone = (v: unknown): ExternalSlotTone | undefined =>
  typeof v === "string" && TONES.has(v as ExternalSlotTone) ? (v as ExternalSlotTone) : undefined;

function parseBadge(v: unknown): ExternalSlotBadge | null {
  if (!isObj(v)) return null;
  const label = str(v.label);
  return label === null ? null : { label, tone: tone(v.tone) };
}

function parseList<T>(raw: unknown, fn: (item: unknown) => T | null): T[] | null {
  if (!Array.isArray(raw) || raw.length > 50) return null;
  const out: T[] = [];
  for (const item of raw) {
    const parsed = fn(item);
    if (!parsed) return null;
    out.push(parsed);
  }
  return out;
}

function isRelPath(v: unknown): v is string {
  if (typeof v !== "string" || v.length === 0 || v.length > 512) return false;
  if (!v.startsWith("/") || v.startsWith("//") || /[\\?#@]/.test(v) || [...v].some((c) => c.charCodeAt(0) < 32 || c.charCodeAt(0) === 127))
    return false;
  if (/%2e|%2f|%5c/i.test(v)) return false;
  return v.split("/").every((s) => s !== "." && s !== "..");
}

function parseBlock(raw: unknown): ExternalSlotBlock | null {
  if (!isObj(raw) || typeof raw.kind !== "string") return null;
  switch (raw.kind) {
    case "text": {
      const text = str(raw.text);
      return text === null ? null : { kind: "text", text, muted: typeof raw.muted === "boolean" ? raw.muted : undefined };
    }
    case "metrics": {
      const items = parseList<ExternalSlotMetric>(raw.items, (x) => {
        if (!isObj(x)) return null;
        const label = str(x.label);
        const value = str(x.value);
        return label !== null && value !== null ? { label, value, tone: tone(x.tone) } : null;
      });
      return items ? { kind: "metrics", items } : null;
    }
    case "list": {
      const title = optStr(raw.title);
      if (title === undefined) return null;
      const items = parseList<ExternalSlotListItem>(raw.items, (x) => {
        if (!isObj(x)) return null;
        const label = str(x.label);
        const detail = optStr(x.detail);
        const badge = optStr(x.badge);
        return label !== null && detail !== undefined && badge !== undefined ? { label, detail, badge, tone: tone(x.tone) } : null;
      });
      return items ? { kind: "list", title, items } : null;
    }
    case "badges": {
      const items = parseList(raw.items, parseBadge);
      return items ? { kind: "badges", items } : null;
    }
    case "notice": {
      const text = str(raw.text);
      return text === null ? null : { kind: "notice", tone: tone(raw.tone) ?? "neutral", text };
    }
    case "action": {
      const label = str(raw.label, 120);
      if (!label?.trim() || !isRelPath(raw.path)) return null;
      const method =
        raw.method === undefined
          ? "POST"
          : typeof raw.method === "string" && METHODS.has(raw.method as ExternalProxyMethod)
            ? (raw.method as ExternalProxyMethod)
            : null;
      if (!method) return null;
      const capability =
        raw.capability === undefined || raw.capability === null
          ? null
          : typeof raw.capability === "string" && raw.capability.trim()
            ? raw.capability
            : undefined;
      if (capability === undefined) return null;
      return { kind: "action", label, path: raw.path, method, capability, payload: raw.payload };
    }
    default:
      return null;
  }
}

/** Validates a safe declarative external plugin UI slot v1 JSON payload (`ADR 0042` Phase 3). */
export function parseExternalSlotPayload(raw: unknown): ExternalSlotPayload | null {
  if (!isObj(raw) || raw.version !== 1 || !Array.isArray(raw.blocks) || raw.blocks.length > 32) return null;
  const title = optStr(raw.title);
  const subtitle = optStr(raw.subtitle);
  if (title === undefined || subtitle === undefined) return null;
  const badge = raw.badge === undefined || raw.badge === null ? null : parseBadge(raw.badge);
  if (raw.badge !== undefined && raw.badge !== null && !badge) return null;
  const blocks: ExternalSlotBlock[] = [];
  for (const b of raw.blocks) {
    const parsed = parseBlock(b);
    if (!parsed) return null;
    blocks.push(parsed);
  }
  return { version: 1, title, subtitle, badge, blocks };
}

const badgeTone = (t?: ExternalSlotTone): BadgeTone => (t === "warning" ? "warn" : (t ?? "neutral"));

const NOTICE_STYLE: Record<ExternalSlotTone, string> = {
  danger: "border-[var(--eh-danger)]/35 bg-[var(--eh-danger-soft)] text-[var(--eh-danger-text)]",
  warning: "border-[var(--eh-warn)]/35 bg-[var(--eh-warn-soft)] text-[var(--eh-warn-text)]",
  success: "border-[var(--eh-success)]/35 bg-[var(--eh-success-soft)] text-[var(--eh-success-text)]",
  accent: "border-[var(--eh-text)]/35 bg-[var(--eh-selected-bg)] text-[var(--eh-text)]",
  neutral: "border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] text-[var(--eh-text-muted)]",
};

/** Pure React renderer for validated declarative external UI slot ASTs using `--eh-*` tokens. */
export function ExternalSlotPayloadRenderer({
  payload,
  busyActionPath,
  onAction,
}: {
  payload: ExternalSlotPayload;
  busyActionPath?: string | null;
  onAction?: (block: Extract<ExternalSlotBlock, { kind: "action" }>) => void;
}) {
  return (
    <div className="flex flex-col gap-2.5">
      {(payload.title || payload.subtitle || payload.badge) && (
        <div className="flex items-start justify-between gap-2">
          <div className="min-w-0">
            {payload.title && <div className="text-list font-semibold text-[var(--eh-text)]">{payload.title}</div>}
            {payload.subtitle && <div className="text-caption text-[var(--eh-text-muted)]">{payload.subtitle}</div>}
          </div>
          {payload.badge && <Badge tone={badgeTone(payload.badge.tone)}>{payload.badge.label}</Badge>}
        </div>
      )}
      {(payload.blocks ?? []).map((block, index) => {
        switch (block.kind) {
          case "text":
            return (
              <p
                key={`t-${index}`}
                className={cn("text-caption leading-relaxed", block.muted ? "text-[var(--eh-text-muted)]" : "text-[var(--eh-text)]")}
              >
                {block.text}
              </p>
            );
          case "metrics":
            return (
              <div key={`m-${index}`} className="grid grid-cols-2 gap-2">
                {block.items.map((item, idx) => (
                  <div
                    key={`${item.label}-${idx}`}
                    className={cn(BOX_CLS, "border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] px-2.5 py-2")}
                  >
                    <div className="text-micro text-[var(--eh-text-faint)]">{item.label}</div>
                    <div className="mt-0.5 text-list font-semibold tabular-nums text-[var(--eh-text)]">{item.value}</div>
                  </div>
                ))}
              </div>
            );
          case "list":
            return (
              <div key={`l-${index}`} className="flex flex-col gap-1.5">
                {block.title && <div className="text-caption font-medium text-[var(--eh-text-muted)]">{block.title}</div>}
                <ul className={cn("divide-y divide-[var(--eh-border-subtle)] border-[var(--eh-border-subtle)]", BOX_CLS)}>
                  {block.items.map((item, idx) => (
                    <li key={`${item.label}-${idx}`} className="flex items-center justify-between gap-2 px-2.5 py-1.5">
                      <div className="min-w-0">
                        <div className="truncate text-caption text-[var(--eh-text)]">{item.label}</div>
                        {item.detail && <div className="truncate text-caption text-[var(--eh-text-muted)]">{item.detail}</div>}
                      </div>
                      {item.badge && <Badge tone={badgeTone(item.tone)}>{item.badge}</Badge>}
                    </li>
                  ))}
                </ul>
              </div>
            );
          case "badges":
            return (
              <div key={`b-${index}`} className="flex flex-wrap items-center gap-1.5">
                {block.items.map((item, idx) => (
                  <Badge key={`${item.label}-${idx}`} tone={badgeTone(item.tone)}>
                    {item.label}
                  </Badge>
                ))}
              </div>
            );
          case "notice":
            return (
              <div key={`n-${index}`} className={cn(BOX_CLS, "px-2.5 py-2 text-caption", NOTICE_STYLE[block.tone])}>
                {block.text}
              </div>
            );
          case "action":
            return (
              <div key={`a-${index}`} className="flex items-center justify-end">
                <Button
                  size="sm"
                  variant="secondary"
                  loading={busyActionPath === block.path}
                  disabled={busyActionPath != null}
                  onClick={() => onAction?.(block)}
                >
                  {block.label}
                </Button>
              </div>
            );
        }
      })}
    </div>
  );
}

/** Lazy-loaded host view for out-of-process external plugin declarative UI slots. */
export default function ExternalSlotView({ plugin, uiSlot, events }: PluginSlotComponentProps) {
  const client = useWorkspace((s) => s.getClient());
  const [payload, setPayload] = useState<ExternalSlotPayload | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busyPath, setBusyPath] = useState<string | null>(null);
  const latestEventAt = events[events.length - 1]?.emittedAt;

  const fetchSlot = useCallback(async () => {
    if (!client || !uiSlot.route) return null;
    const res = await client.proxyExternalPlugin(plugin.id, { method: "GET", path: uiSlot.route, capability: "register_routes" });
    return res.slotPayload ?? parseExternalSlotPayload(res.body);
  }, [client, plugin.id, uiSlot.route]);

  useEffect(() => {
    void latestEventAt;
    let active = true;
    fetchSlot()
      .then((parsed) => {
        if (!active || !client || !uiSlot.route) return;
        if (parsed) {
          setError(null);
          setPayload(parsed);
        } else {
          setPayload(null);
          setError("External slot returned an invalid declarative payload.");
        }
      })
      .catch((err: unknown) => {
        if (active) setError(err instanceof Error ? err.message : "Failed to load external slot.");
      });
    return () => {
      active = false;
    };
  }, [client, uiSlot.route, latestEventAt, fetchSlot]);

  const handleAction = useCallback(
    async (block: Extract<ExternalSlotBlock, { kind: "action" }>) => {
      if (!client) return;
      setBusyPath(block.path);
      setError(null);
      try {
        const res = await client.proxyExternalPlugin(plugin.id, {
          method: block.method ?? "POST",
          path: block.path,
          capability: block.capability ?? "register_routes",
          body: block.payload,
        });
        const next = res.slotPayload ?? parseExternalSlotPayload(res.body) ?? (await fetchSlot());
        if (next) setPayload(next);
      } catch (err) {
        setError(err instanceof Error ? err.message : "External slot action failed.");
      } finally {
        setBusyPath(null);
      }
    },
    [client, plugin.id, fetchSlot],
  );

  if (uiSlot.slot === "task.badge") {
    return (
      <Badge tone={badgeTone(payload?.badge?.tone)} data-testid={`external-slot-badge-${plugin.id}-${uiSlot.slotId}`}>
        {payload?.badge?.label ?? payload?.title ?? uiSlot.title}
      </Badge>
    );
  }

  return (
    <Card data-testid={`external-slot-${plugin.id}-${uiSlot.slotId}`}>
      <CardHeader className="items-center">
        <div className="min-w-0">
          <CardTitle>{uiSlot.title}</CardTitle>
          {uiSlot.description && <CardDescription>{uiSlot.description}</CardDescription>}
        </div>
        <Badge tone="neutral" variant="outline">
          {plugin.name}
        </Badge>
      </CardHeader>
      <CardBody className="flex flex-col gap-2 pt-1">
        {error && <div className={cn(BOX_CLS, "px-2.5 py-2 text-caption", NOTICE_STYLE.danger)}>{error}</div>}
        {payload ? (
          <ExternalSlotPayloadRenderer
            payload={payload}
            busyActionPath={busyPath}
            onAction={(b) => {
              handleAction(b).catch(() => undefined);
            }}
          />
        ) : (
          !error && <div className="text-caption text-[var(--eh-text-faint)]">Loading plugin view...</div>
        )}
      </CardBody>
    </Card>
  );
}
