import type {
  JisrConfigView,
  JisrConnectorSummaryView,
  JisrStatusResponse,
  JisrStorageMode,
  JisrTelemetryView,
} from "@opensecond/api-types";

/** Visual tone hints for Jisr status badges. */
export type JisrBadgeTone = "accent" | "success" | "warn" | "neutral";

/** Serializable status badge descriptor matching Desktop's Jisr settings card. */
export interface JisrStatusBadge {
  readonly key: string;
  readonly label: string;
  readonly tone: JisrBadgeTone;
}

/** Formats the active/disabled mode KPI label for Jisr. */
export function formatJisrModeLabel(config: Pick<JisrConfigView, "enabled">): string {
  return config.enabled ? "Active" : "Disabled";
}

/** Formats enabled versus configured connector counts. */
export function formatJisrConnectorsRatioLabel(connectors: Pick<JisrConnectorSummaryView, "enabledCount" | "configuredCount">): string {
  return `${connectors.enabledCount} / ${connectors.configuredCount}`;
}

/** Formats received versus rejected webhook counts. */
export function formatJisrWebhooksRatioLabel(telemetry: Pick<JisrTelemetryView, "webhooksReceived" | "webhooksRejected">): string {
  return `${telemetry.webhooksReceived} / ${telemetry.webhooksRejected}`;
}

/** Formats the active Jisr storage backend badge label. */
export function formatJisrStorageModeLabel(storageMode: JisrStorageMode): string {
  return storageMode === "file" ? "SQLite file" : "In-memory";
}

/** Formats a connector identifier into its human-readable display name. */
export function formatJisrConnectorName(connectorId: string): string {
  const trimmed = connectorId.trim();
  if (trimmed.length === 0) return "";
  if (trimmed.toLowerCase() === "github") return "GitHub";
  const first = trimmed[0];
  return first ? `${first.toUpperCase()}${trimmed.slice(1)}` : "";
}

/** Derives the ordered status badges shown on Desktop's Jisr settings card. */
export function getJisrStatusBadges(
  status: Pick<JisrStatusResponse, "inboundOnly" | "storageMode" | "availableConnectors">,
): readonly JisrStatusBadge[] {
  const badges: JisrStatusBadge[] = [];
  if (status.inboundOnly) {
    badges.push({ key: "dir", label: "Inbound-only", tone: "success" });
  }
  badges.push({
    key: "db",
    label: formatJisrStorageModeLabel(status.storageMode),
    tone: status.storageMode === "file" ? "accent" : "neutral",
  });
  for (const connector of status.availableConnectors) {
    const trimmed = connector.trim();
    if (trimmed.length === 0) continue;
    const normalized = trimmed.toLowerCase();
    badges.push({
      key: normalized === "github" ? "gh" : normalized,
      label: formatJisrConnectorName(trimmed),
      tone: "neutral",
    });
  }
  return badges;
}

/** Returns `true` when any configured connector reports warning or down health. */
export function hasDegradedJisrConnectors(connectors: Pick<JisrConnectorSummaryView, "warnCount" | "downCount">): boolean {
  return connectors.warnCount > 0 || connectors.downCount > 0;
}
