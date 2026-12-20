import { useState } from "react";
import type { PerceiveConfigView, PerceiveProbeResponse, PerceiveSummaryResponse } from "@/api/types.ts";
import { Badge, Button, Checkbox, Input, type BadgeTone } from "@/design-system/index.ts";
import { PluginSettingsCard } from "@/plugins/PluginSettingsKit.tsx";
import { createPluginSummaryStore, usePluginSummary } from "@/plugins/createPluginSummaryStore.ts";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

const store = createPluginSummaryStore<PerceiveSummaryResponse, PerceiveConfigView>({
  pluginId: "perceive",
  fallbackError: "Load failed",
  fetchSummary: (c) => c.getPerceivePluginSummary(),
  applyConfig: (s, config) => ({ ...s, config }),
});

/** Clears cached Perceive summary state (for test isolation). */
export function resetPerceiveSummaryCache(): void {
  store.reset();
}

/** Lazy `settings.panel` card inside Settings -> Connections showing Perceive status, grounding, probe, and calibration reload. */
export function PerceiveSettingsPanel({ plugin, events }: PluginSlotComponentProps) {
  const client = useWorkspace((s) => s.getClient());
  const { summary: s, loading } = usePluginSummary(store, events);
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
    store.setConfig(await client.updatePerceivePluginConfig({ [key]: val }));
    await store.refresh(client);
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
      await client.reloadPerceiveCalibration({
        ...(manifestPath.trim() ? { manifestPath: manifestPath.trim() } : {}),
        ...(calibrationPath.trim() ? { calibrationPath: calibrationPath.trim() } : {}),
        ...(modelPath.trim() ? { modelPath: modelPath.trim() } : {}),
        ...(expectedSha256.trim() ? { expectedSha256: expectedSha256.trim() } : {}),
        resetOnlinePlatt: resetPlatt,
      });
      await store.refresh(client);
      setReloadOpen(false);
    } catch (err) {
      setActionError(err instanceof Error ? err.message : "Calibration reload failed");
    } finally {
      setReloading(false);
    }
  };

  const badges: Array<[string, string, BadgeTone]> = s
    ? [
        ["mode", s.backend.kind, s.backend.configured ? "accent" : "neutral"],
        ["cal", s.calibration.loaded ? "calibration.json" : "Default cutoffs", s.calibration.loaded ? "success" : "neutral"],
        ["sha", s.artifact.verified ? "SHA-256 verified" : "Weights unverified", s.artifact.verified ? "success" : "neutral"],
        ["w", "No bundled weights", "neutral"],
      ]
    : [];

  return (
    <PluginSettingsCard
      testId="perceive-settings-panel"
      icon="eye"
      plugin={plugin}
      loading={loading}
      togglesDisabled={!client || !s}
      onRefresh={() => {
        if (client) store.refresh(client).catch(() => undefined);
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
        { label: "Cutoffs", value: s ? `${s.calibration.tauLow.toFixed(2)} / ${s.calibration.tauHigh.toFixed(2)}` : "—" },
        { label: "Local / Esc", value: s ? `${s.telemetry.acceptedLocal} / ${s.telemetry.escalated}` : "—" },
        { label: "Claims", value: s ? `${s.telemetry.mutatedClaims} / ${s.telemetry.quarantinedClaims}` : "—" },
      ]}
      toggles={(
        [
          ["injectTurnContext", "Turn context", "Inject annotations before turns.", s?.config.injectTurnContext ?? true],
          ["observeTurns", "Observe turns", "Run perception after turns.", s?.config.observeTurns ?? true],
        ] as const
      ).map(([key, label, description, checked]) => ({ key, label, description, checked, onToggle: toggle(key) }))}
      badges={badges.map(([key, label, tone]) => ({ key, label, tone }))}
    >
      {s?.grounding && (
        <div
          data-testid="perceive-grounding-status"
          className="flex flex-wrap items-center gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] px-2.5 py-2 text-caption"
        >
          <Badge tone={s.grounding.active ? "success" : "neutral"}>
            {s.grounding.active ? "Chat grounding: Active" : "Chat grounding: Inactive"}
          </Badge>
          {s.grounding.consumers.length > 0 && (
            <span className="text-[var(--eh-text-muted)]">Consumers: {s.grounding.consumers.join(", ")}</span>
          )}
          <span className="tabular-nums text-[var(--eh-text-muted)]">
            {s.grounding.packetsEmitted} emitted / {s.grounding.packetsDelivered} delivered
          </span>
          {s.calibration.targetRiskAlpha != null && (
            <span className="text-micro text-[var(--eh-text-faint)]">α={s.calibration.targetRiskAlpha}</span>
          )}
          {s.calibration.calibrationN != null && (
            <span className="text-micro text-[var(--eh-text-faint)]">n={s.calibration.calibrationN}</span>
          )}
          {s.calibration.calibrationSha256 && (
            <span className="font-mono text-micro text-[var(--eh-text-faint)]">{s.calibration.calibrationSha256.slice(0, 12)}</span>
          )}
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
          {probe.backend.latencyMs != null && <span>{probe.backend.latencyMs.toFixed(1)} ms</span>}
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
