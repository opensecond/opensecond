import { useCallback, useEffect, useState } from "react";
import type { WakeFitResponse, WakeReceiptView, WakeSummaryResponse } from "@/api/types.ts";
import { Badge, Button, Card, CardBody, Input, SegmentedControl, Switch, useToast } from "@/design-system/index.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

const pct = (v: number | null | undefined) => (typeof v === "number" && Number.isFinite(v) ? `${Math.round(v * 100)}%` : "—");

/** Lazy Wake Active / Shadow / Off gate configuration, scoreboard, and fit/apply panel. */
export default function WakeSettingsPanel() {
  const client = useWorkspace((s) => s.getClient());
  const { pushToast } = useToast();
  const [summary, setSummary] = useState<WakeSummaryResponse | null>(null);
  const [fit, setFit] = useState<WakeFitResponse | null>(null);
  const [receipts, setReceipts] = useState<WakeReceiptView[] | null>(null);
  const [loading, setLoading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [applying, setApplying] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [fitError, setFitError] = useState<string | null>(null);

  const [baseCost, setBaseCost] = useState("");
  const [quietPenalty, setQuietPenalty] = useState("");
  const [digestSecs, setDigestSecs] = useState("");
  const [alwaysKinds, setAlwaysKinds] = useState("");

  const syncForm = (s: WakeSummaryResponse) => {
    setBaseCost(String(s.config.baseCost));
    setQuietPenalty(String(s.config.quietHoursPenalty));
    setDigestSecs(String(s.config.digestAfterSecs));
    setAlwaysKinds(s.config.alwaysWakeKinds.join(", "));
  };

  const loadSummary = useCallback(async () => {
    if (!client || typeof client.getWakeSummary !== "function") return;
    setLoading(true);
    setError(null);
    try {
      const s = await client.getWakeSummary({ days: 7 });
      setSummary(s);
      syncForm(s);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not load Wake status");
    } finally {
      setLoading(false);
    }
  }, [client]);

  useEffect(() => {
    loadSummary().catch(() => undefined);
  }, [loadSummary]);

  if (!client || typeof client.getWakeSummary !== "function") return null;

  const updateConfig = async (patch: Parameters<typeof client.updateWakeConfig>[0]) => {
    setSaving(true);
    setError(null);
    try {
      const cfg = await client.updateWakeConfig(patch);
      setSummary((cur) => (cur ? { ...cur, config: cfg } : cur));
      if (summary) syncForm({ ...summary, config: cfg });
      pushToast({ title: "Updated Wake gate", tone: "success" });
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not update Wake settings");
    } finally {
      setSaving(false);
    }
  };

  const checkFit = async () => {
    setFitError(null);
    try {
      setFit(await client.getWakeFit({ days: 7 }));
    } catch (err) {
      setFitError(err instanceof Error ? err.message : "Could not compute fit");
    }
  };

  const applyFit = async () => {
    setApplying(true);
    setFitError(null);
    try {
      const res = await client.applyWakeFit({ days: 7 });
      setSummary((cur) => (cur ? { ...cur, config: res.config } : cur));
      if (summary) syncForm({ ...summary, config: res.config });
      pushToast({ title: "Applied fitted Wake cost constants", tone: "success" });
      await checkFit();
    } catch (err) {
      setFitError(err instanceof Error ? err.message : "Could not apply fit");
    } finally {
      setApplying(false);
    }
  };

  const loadReceipts = async () => {
    try {
      const res = await client.getWakeReceipts({ days: 7, limit: 15 });
      setReceipts(res.receipts);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not load receipts");
    }
  };

  const cfg = summary?.config;

  return (
    <Card data-testid="wake-settings-panel">
      <CardBody className="flex flex-col gap-3.5 py-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <div className="flex items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
              <span>Wake Gate</span>
              {cfg && <Badge tone={cfg.mode === "active" ? "success" : "neutral"}>{cfg.mode}</Badge>}
            </div>
            <p className="text-caption text-[var(--eh-text-muted)]">
              Value-of-Computation gate for event wakes with online forgetting and cost-constant fitting.
            </p>
          </div>
          <div className="flex items-center gap-2">
            <div data-testid="wake-mode-control">
              <SegmentedControl
                size="sm"
                aria-label="Wake mode"
                value={cfg?.mode ?? "active"}
                onChange={(mode) => {
                  updateConfig({ mode: mode }).catch(() => undefined);
                }}
                options={[
                  { value: "active", label: "Active" },
                  { value: "shadow", label: "Shadow" },
                  { value: "off", label: "Off" },
                ]}
              />
            </div>
            <Button
              size="sm"
              variant="ghost"
              disabled={loading}
              onClick={() => {
                loadSummary().catch(() => undefined);
              }}
            >
              Refresh
            </Button>
          </div>
        </div>

        {summary && (
          <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
            <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-2.5 py-2">
              <div className="text-micro text-[var(--eh-text-faint)]">Joined receipts</div>
              <div className="text-body font-semibold tabular-nums text-[var(--eh-text)]">{summary.score.joined}</div>
            </div>
            <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-2.5 py-2">
              <div className="text-micro text-[var(--eh-text-faint)]">Precision / Recall</div>
              <div className="text-body font-semibold tabular-nums text-[var(--eh-text)]">
                {pct(summary.score.precision)} / {pct(summary.score.recall)}
              </div>
            </div>
            <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-2.5 py-2">
              <div className="text-micro text-[var(--eh-text-faint)]">W / A / D / X</div>
              <div className="text-body font-semibold tabular-nums text-[var(--eh-text)]">
                {summary.score.wouldWake} / {summary.score.wouldAsk} / {summary.score.wouldDefer} / {summary.score.wouldDrop}
              </div>
            </div>
            <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-2.5 py-2">
              <div className="text-micro text-[var(--eh-text-faint)]">Base / Quiet cost</div>
              <div className="text-body font-semibold tabular-nums text-[var(--eh-text)]">
                {summary.config.baseCost} / {summary.config.quietHoursPenalty}
              </div>
            </div>
          </div>
        )}

        {cfg && (
          <div className="flex flex-col gap-2.5 border-t border-[var(--eh-border-subtle)] pt-3">
            <div className="flex flex-wrap gap-5">
              <Switch
                checked={cfg.askEnabled}
                label={`Ask outcome (act ${pct(cfg.actThreshold)}, ask ${pct(cfg.askThreshold)})`}
                onCheckedChange={(askEnabled) => {
                  updateConfig({ askEnabled }).catch(() => undefined);
                }}
              />
              <Switch
                checked={cfg.forgetting}
                label={`Forgetting & CUSUM (${cfg.forgetting ? `${Math.round(cfg.forgettingHalfLifeSecs / 86_400)}d · ${cfg.cusumThreshold.toFixed(1)} nats` : "off"})`}
                onCheckedChange={(forgetting) => {
                  updateConfig({ forgetting }).catch(() => undefined);
                }}
              />
            </div>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
              <Input label="Base cost" inputSize="sm" value={baseCost} onChange={(e) => setBaseCost(e.target.value)} />
              <Input label="Quiet hours penalty" inputSize="sm" value={quietPenalty} onChange={(e) => setQuietPenalty(e.target.value)} />
              <Input label="Digest after (sec)" inputSize="sm" value={digestSecs} onChange={(e) => setDigestSecs(e.target.value)} />
            </div>
            <div className="flex flex-wrap items-end gap-2">
              <div className="min-w-0 flex-1">
                <Input
                  label="Always-wake event kinds (comma-separated)"
                  inputSize="sm"
                  value={alwaysKinds}
                  onChange={(e) => setAlwaysKinds(e.target.value)}
                />
              </div>
              <Button
                size="sm"
                variant="secondary"
                loading={saving}
                onClick={() => {
                  const kinds = alwaysKinds
                    .split(",")
                    .map((k) => k.trim())
                    .filter(Boolean);
                  updateConfig({
                    baseCost: Number(baseCost),
                    quietHoursPenalty: Number(quietPenalty),
                    digestAfterSecs: Math.round(Number(digestSecs)),
                    alwaysWakeKinds: kinds,
                  }).catch(() => undefined);
                }}
              >
                Save settings
              </Button>
            </div>
          </div>
        )}

        <div data-testid="wake-fit-panel" className="flex flex-col gap-2 border-t border-[var(--eh-border-subtle)] pt-3">
          <div className="flex flex-wrap items-center gap-2">
            <Button
              size="sm"
              variant="secondary"
              onClick={() => {
                checkFit().catch(() => undefined);
              }}
            >
              Check fit
            </Button>
            {fit && (
              <Button
                size="sm"
                variant="primary"
                data-testid="wake-fit-apply-btn"
                loading={applying}
                disabled={!fit.canApply}
                onClick={() => {
                  applyFit().catch(() => undefined);
                }}
              >
                Apply fitted constants
              </Button>
            )}
            <Button
              size="sm"
              variant="ghost"
              onClick={() => {
                loadReceipts().catch(() => undefined);
              }}
            >
              Load receipts
            </Button>
          </div>
          {fit && (
            <div className="flex flex-wrap items-center gap-2 text-caption text-[var(--eh-text-muted)]">
              <Badge tone="neutral">
                {fit.samples} / {fit.minSamples} samples
              </Badge>
              <span>day={fit.daytimeSamples}</span>
              <span>quiet={fit.quietSamples}</span>
              <span>
                loss {fit.currentLoss.toFixed(2)} → {fit.fittedLoss.toFixed(2)}
              </span>
              {fit.baseCost != null && <span>base={fit.baseCost.toFixed(2)}</span>}
              {fit.quietHoursPenalty != null && <span>quiet={fit.quietHoursPenalty.toFixed(2)}</span>}
            </div>
          )}
          {fitError && (
            <p data-testid="wake-fit-error" className="text-caption text-[var(--eh-danger)]">
              {fitError}
            </p>
          )}
        </div>

        {receipts && receipts.length > 0 && (
          <div className="flex flex-col gap-1 border-t border-[var(--eh-border-subtle)] pt-2">
            {receipts.slice(0, 5).map((r) => (
              <div key={r.id} className="flex flex-wrap items-center gap-1.5 text-micro text-[var(--eh-text-muted)]">
                <span className="font-mono text-[var(--eh-text)]">{r.id}</span>
                <Badge tone="neutral">{r.verdict}</Badge>
                <span>applied={r.applied}</span>
                {r.outcome && <Badge tone={r.outcome === "no_reply" ? "neutral" : "success"}>{r.outcome}</Badge>}
              </div>
            ))}
          </div>
        )}

        {error && <p className="text-caption text-[var(--eh-danger)]">{error}</p>}
      </CardBody>
    </Card>
  );
}
