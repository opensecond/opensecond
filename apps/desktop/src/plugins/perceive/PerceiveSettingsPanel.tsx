import { useState } from "react";
import {
  buildPerceiveReloadRequest,
  formatPerceiveClaimsRatioLabel,
  formatPerceiveCutoffsLabel,
  formatPerceiveDecisionsRatioLabel,
  formatPerceiveGroundingLabel,
  formatPerceiveGroundingPacketsLabel,
  formatPerceiveProbeLatency,
  formatPerceiveShortSha,
  getPerceiveStatusBadges,
} from "@opensecond/ext-perceive/model";
import type { PerceiveProbeResponse } from "@/api/types.ts";
import { Badge, Button, Checkbox, Input } from "@/design-system/index.ts";
import { PluginSettingsCard } from "@/plugins/PluginSettingsKit.tsx";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { refreshPerceiveSummary, setPerceiveConfigInCache, usePerceiveSummary } from "./perceiveSummaryCache.ts";

export { resetPerceiveSummaryCache } from "./perceiveSummaryCache.ts";

/** Lazy `settings.panel` card inside Settings -> Connections showing Perceive status, grounding, probe, and calibration reload. */
export function PerceiveSettingsPanel({ plugin, events }: PluginSlotComponentProps) {
  const client = useWorkspace((s) => s.getClient());
  const { summary: s, loading } = usePerceiveSummary(events);
  const [probing, setProbing] = useState(false);
  const [probe, setProbe] = useState<PerceiveProbeResponse | null>(null);
  const [reloadOpen, setReloadOpen] = useState(false);
  const [manifestPath, setManifestPath] = useState("");
  const [calibrationPath, setCalibrationPath] = useState("");
  const [modelPath, setModelPath] = useState("");
  const [expectedSha256, setExpectedSha256] = useState("");
  const [resetPlatt, setResetPlatt] = useState(false);
  const [reloading, setReloading] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);

  const toggle = (key: "injectTurnContext" | "observeTurns") => async (val: boolean) => {
    if (!client) return;
    setPerceiveConfigInCache(await client.updatePerceivePluginConfig({ [key]: val }));
    await refreshPerceiveSummary(client);
  };

  const handleProbe = async () => {
    if (!client || typeof client.probePerceivePlugin !== "function") return;
    setProbing(true);
    setActionError(null);
    try {
      setProbe(await client.probePerceivePlugin());
    } catch (err) {
      setActionError(err instanceof Error ? err.message : "Probe failed");
    } finally {
      setProbing(false);
    }
  };

  const handleReload = async () => {
    if (!client || typeof client.reloadPerceiveCalibration !== "function") return;
    setReloading(true);
    setActionError(null);
    try {
      await client.reloadPerceiveCalibration(
        buildPerceiveReloadRequest({
          manifestPath,
          calibrationPath,
          modelPath,
          expectedSha256,
          resetOnlinePlatt: resetPlatt,
        }),
      );
      await refreshPerceiveSummary(client);
      setReloadOpen(false);
    } catch (err) {
      setActionError(err instanceof Error ? err.message : "Calibration reload failed");
    } finally {
      setReloading(false);
    }
  };

  const badges = s ? getPerceiveStatusBadges(s) : [];
  const shortSha = s ? formatPerceiveShortSha(s.calibration.calibrationSha256) : null;
  const probeLatency = probe ? formatPerceiveProbeLatency(probe.backend.latencyMs) : null;

  return (
    <PluginSettingsCard
      testId="perceive-settings-panel"
      icon="eye"
      plugin={plugin}
      loading={loading}
      togglesDisabled={!client || !s}
      onRefresh={() => {
        if (client) refreshPerceiveSummary(client).catch(() => undefined);
      }}
      headerActions={
        client && (typeof client.probePerceivePlugin === "function" || typeof client.reloadPerceiveCalibration === "function") ? (
          <div className="flex items-center gap-2">
            {typeof client.probePerceivePlugin === "function" && (
              <Button
                size="sm"
                variant="secondary"
                data-testid="perceive-probe-btn"
                loading={probing}
                onClick={() => {
                  handleProbe().catch(() => undefined);
                }}
              >
                Probe backend
              </Button>
            )}
            {typeof client.reloadPerceiveCalibration === "function" && (
              <Button size="sm" variant="ghost" data-testid="perceive-reload-calibration-btn" onClick={() => setReloadOpen((v) => !v)}>
                Reload calibration
              </Button>
            )}
          </div>
        ) : undefined
      }
      kpis={[
        { label: "Backend", value: s ? s.backend.label : "—", truncate: true },
        { label: "Cutoffs", value: s ? formatPerceiveCutoffsLabel(s.calibration) : "—" },
        { label: "Local / Esc", value: s ? formatPerceiveDecisionsRatioLabel(s.telemetry) : "—" },
        { label: "Claims", value: s ? formatPerceiveClaimsRatioLabel(s.telemetry) : "—" },
      ]}
      toggles={(
        [
          ["injectTurnContext", "Turn context", "Inject annotations before turns.", s?.config.injectTurnContext ?? true],
          ["observeTurns", "Observe turns", "Run perception after turns.", s?.config.observeTurns ?? true],
        ] as const
      ).map(([key, label, description, checked]) => ({ key, label, description, checked, onToggle: toggle(key) }))}
      badges={[...badges]}
    >
      {s?.grounding && (
        <div
          data-testid="perceive-grounding-status"
          className="flex flex-wrap items-center gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] px-2.5 py-2 text-caption"
        >
          <Badge tone={s.grounding.active ? "success" : "neutral"}>{formatPerceiveGroundingLabel(s.grounding)}</Badge>
          {s.grounding.consumers.length > 0 && (
            <span className="text-[var(--eh-text-muted)]">Consumers: {s.grounding.consumers.join(", ")}</span>
          )}
          <span className="tabular-nums text-[var(--eh-text-muted)]">{formatPerceiveGroundingPacketsLabel(s.grounding)}</span>
          {s.calibration.targetRiskAlpha != null && (
            <span className="text-micro text-[var(--eh-text-faint)]">α={s.calibration.targetRiskAlpha}</span>
          )}
          {s.calibration.calibrationN != null && (
            <span className="text-micro text-[var(--eh-text-faint)]">n={s.calibration.calibrationN}</span>
          )}
          {shortSha && <span className="font-mono text-micro text-[var(--eh-text-faint)]">{shortSha}</span>}
          {s.artifact.manifestVersion && (
            <span className="text-micro text-[var(--eh-text-faint)]">manifest {s.artifact.manifestVersion}</span>
          )}
          {!s.grounding.active && s.grounding.inactiveReason && (
            <span className="text-micro text-[var(--eh-text-muted)]">{s.grounding.inactiveReason}</span>
          )}
        </div>
      )}

      {probe && (
        <div data-testid="perceive-probe-result" className="flex flex-wrap items-center gap-2 text-caption text-[var(--eh-text-muted)]">
          <Badge tone={probe.backend.reachable ? "success" : "warn"}>{probe.backend.reachable ? "Reachable" : "Unreachable"}</Badge>
          {probeLatency && <span>{probeLatency}</span>}
          <span>grounding={String(probe.groundingActive)}</span>
          {probe.artifactError && <span className="text-[var(--eh-danger)]">{probe.artifactError}</span>}
        </div>
      )}

      {reloadOpen && (
        <div className="flex flex-col gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] p-2.5">
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
            <Input label="Manifest path" inputSize="sm" value={manifestPath} onChange={(e) => setManifestPath(e.target.value)} />
            <Input label="Calibration path" inputSize="sm" value={calibrationPath} onChange={(e) => setCalibrationPath(e.target.value)} />
            <Input label="GGUF model path" inputSize="sm" value={modelPath} onChange={(e) => setModelPath(e.target.value)} />
            <Input
              label="Expected SHA-256"
              inputSize="sm"
              monospace
              value={expectedSha256}
              onChange={(e) => setExpectedSha256(e.target.value)}
            />
          </div>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <Checkbox label="Reset online Platt calibrator" checked={resetPlatt} onCheckedChange={setResetPlatt} />
            <Button
              size="sm"
              variant="primary"
              loading={reloading}
              onClick={() => {
                handleReload().catch(() => undefined);
              }}
            >
              Verify &amp; reload
            </Button>
          </div>
        </div>
      )}

      {actionError && (
        <p data-testid="perceive-action-error" className="text-caption text-[var(--eh-danger)]">
          {actionError}
        </p>
      )}
    </PluginSettingsCard>
  );
}

export default PerceiveSettingsPanel;
