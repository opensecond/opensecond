import { useEffect, useMemo, useState } from "react";
import type { LabDecisionCounts, LabReplay, LabReplayRequest, LabThresholds } from "@/api/types.ts";
import { Badge, Button, Icon } from "@/design-system/index.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { STAGE_LABEL, VERDICT_LABEL, count, decisionLabel, fixed, pct } from "./labFormat.ts";
import { previewReplay } from "./labPreview.ts";

type Knob = "tauLow" | "tauHigh" | "minMutationMargin" | "stickinessKappa" | "attachThreshold" | "minMargin";

const KNOBS: ReadonlyArray<readonly [Knob, string, string, number, number]> = [
  ["tauLow", "τ low", "Abstain below", 1, 0.005],
  ["tauHigh", "τ high", "Accept at or above", 1, 0.005],
  ["minMutationMargin", "Mutation margin floor", "Escalate below", 3, 0.05],
  ["stickinessKappa", "Stickiness κ", "Focus stack prior", 8, 0.1],
  ["attachThreshold", "Attach threshold", "Join frame floor", 1, 0.01],
  ["minMargin", "Min margin", "Lead over runner-up", 1, 0.01],
];

const ROWS: ReadonlyArray<readonly [keyof LabDecisionCounts, string, string]> = [
  ["accept", "Accept", "Perceive"],
  ["escalate", "Escalate", "Perceive"],
  ["abstain", "Abstain", "Perceive"],
  ["attach", "Attach", "Focus"],
  ["switches", "Focus switches", "Focus"],
  ["candidates", "New topic", "Focus"],
  ["focusAbstain", "Held back", "Focus"],
];

function pick(t: LabThresholds): Record<Knob, number> {
  return Object.fromEntries(KNOBS.map(([k]) => [k, t[k]])) as Record<Knob, number>;
}

function Delta({ before, after }: { before: number; after: number }) {
  const d = after - before;
  if (d === 0) return <span className="lab-delta">±0</span>;
  return <span className={d > 0 ? "lab-delta lab-delta-up" : "lab-delta lab-delta-down"}>{d > 0 ? `+${count(d)}` : `−${count(-d)}`}</span>;
}

/** Sliders over the current thresholds; each change replays the window in the server's pure-Rust replay. */
export function LabReplayView({ days }: { days: number }) {
  const client = useWorkspace((s) => s.getClient());
  const preview = useWorkspace((s) => s.connectionMode === "preview");
  const [current, setCurrent] = useState<LabThresholds | null>(null);
  const [knobs, setKnobs] = useState<Record<Knob, number> | null>(null);
  const [result, setResult] = useState<LabReplay | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [running, setRunning] = useState(false);
  const request = useMemo<LabReplayRequest>(() => ({ ...(knobs ?? {}), days }), [knobs, days]);
  const key = JSON.stringify(request);

  useEffect(() => {
    const body = JSON.parse(key) as LabReplayRequest;
    if (body.tauLow != null && body.tauHigh != null && body.tauLow >= body.tauHigh) {
      setError("τ low must stay below τ high.");
      return undefined;
    }
    let live = true;
    const timer = setTimeout(() => {
      setRunning(true);
      Promise.resolve()
        .then(() => (preview || !client ? previewReplay(body) : client.replayLab(body)))
        .then((next) => {
          if (!live) return;
          setResult(next);
          setError(null);
          setCurrent((c) => c ?? next.current);
          setKnobs((k) => k ?? pick(next.current));
        })
        .catch((err: unknown) => {
          if (live) setError(err instanceof Error ? err.message : "The replay did not run.");
        })
        .finally(() => {
          if (live) setRunning(false);
        });
    }, 200);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [client, preview, key]);

  const moved = Boolean(current && knobs && KNOBS.some(([k]) => Math.abs(knobs[k] - current[k]) > 1e-9));

  return (
    <div className="lab-section" data-testid="lab-replay">
      <p className="lab-lede">What-if over the last {days === 1 ? "24 h" : `${days} days`}. Nothing live changes.</p>
      <div className="lab-replay">
        <section className="lab-card lab-knobs" aria-label="Candidate thresholds">
          <div className="lab-card-head">
            <h3 className="lab-card-title">Candidate thresholds</h3>
            <Button
              size="sm"
              variant="ghost"
              disabled={!moved}
              iconLeft={<Icon name="rotate-ccw" className="h-3.5 w-3.5" />}
              onClick={() => current && setKnobs(pick(current))}
            >
              Reset
            </Button>
          </div>
          {KNOBS.map(([key, label, hint, max, step]) => {
            const value = knobs?.[key] ?? 0;
            const changed = current ? Math.abs(value - current[key]) > 1e-9 : false;
            const d = step < 0.01 ? 3 : 2;
            return (
              <label key={key} className="lab-knob">
                <span className="lab-knob-head">
                  <span className="lab-knob-label">{label}</span>
                  <span className={changed ? "lab-knob-value lab-knob-changed" : "lab-knob-value"}>
                    {value.toFixed(d)}
                    {changed && current && <span className="lab-knob-was"> was {current[key].toFixed(d)}</span>}
                  </span>
                </span>
                <input
                  type="range"
                  className="lab-range"
                  min={0}
                  max={max}
                  step={step}
                  value={value}
                  disabled={!knobs}
                  aria-label={label}
                  onChange={(e) => {
                    const next = Number(e.target.value);
                    setKnobs((prev) => (prev ? { ...prev, [key]: next } : prev));
                  }}
                />
                <span className="lab-knob-hint">{hint}</span>
              </label>
            );
          })}
        </section>

        <section className="lab-card lab-outcome" aria-live="polite">
          <div className="lab-card-head">
            <h3 className="lab-card-title">Before vs after</h3>
            {result && (
              <span className="lab-muted" data-testid="lab-replay-stats">
                {count(result.replayed)} receipts in {(result.elapsedMicros / 1000).toFixed(1)} ms ·{" "}
                {pct(result.replayed ? result.exact / result.replayed : null)} exact
                {running ? " · replaying…" : ""}
              </span>
            )}
          </div>
          {error && <p className="lab-error">{error}</p>}
          {result ? (
            <>
              <table className="lab-table">
                <thead>
                  <tr>
                    <th scope="col">Decision</th>
                    <th scope="col">Before</th>
                    <th scope="col">After</th>
                    <th scope="col">Δ</th>
                  </tr>
                </thead>
                <tbody>
                  {ROWS.map(([key, label, stage]) => (
                    <tr key={key} className={result.before[key] !== result.after[key] ? "lab-tr-changed" : undefined}>
                      <th scope="row">
                        <span className="lab-tr-stage">{stage}</span> {label}
                      </th>
                      <td>{count(result.before[key])}</td>
                      <td>{count(result.after[key])}</td>
                      <td>
                        <Delta before={result.before[key]} after={result.after[key]} />
                      </td>
                    </tr>
                  ))}
                  <tr>
                    <th scope="row">
                      <span className="lab-tr-stage">Labels</span> Precision ({count(result.labeled)} labeled)
                    </th>
                    <td>{pct(result.precisionBefore, 1)}</td>
                    <td>{pct(result.precisionAfter, 1)}</td>
                    <td>
                      {result.precisionBefore !== null &&
                      result.precisionBefore !== undefined &&
                      result.precisionAfter !== null &&
                      result.precisionAfter !== undefined ? (
                        <span className="lab-delta">
                          {result.precisionAfter >= result.precisionBefore ? "+" : "−"}
                          {Math.abs((result.precisionAfter - result.precisionBefore) * 100).toFixed(1)} pts
                        </span>
                      ) : (
                        <span className="lab-delta">—</span>
                      )}
                    </td>
                  </tr>
                </tbody>
              </table>
              <div className="lab-flips">
                <h4 className="lab-flips-title">
                  {count(result.changed)} receipts decided differently
                  {result.changed > result.flips.length ? ` · first ${result.flips.length} shown, labeled first` : ""}
                </h4>
                {result.flips.length === 0 ? (
                  <p className="lab-muted">Move a slider to preview flips.</p>
                ) : (
                  <ul className="lab-flip-list">
                    {result.flips.map((f) => (
                      <li key={f.receiptId} className="lab-flip">
                        <span className="lab-stage">{STAGE_LABEL[f.stage]}</span>
                        <span className="lab-flip-move">
                          {decisionLabel(f.before)} <Icon name="arrow-right" className="lab-flip-arrow" aria-hidden="true" />{" "}
                          {decisionLabel(f.after)}
                        </span>
                        <span className="lab-flip-value">{fixed(f.value)}</span>
                        {f.verdict && (
                          <Badge tone={f.verdict === "right" ? "success" : "danger"} variant="outline">
                            {VERDICT_LABEL[f.verdict]}
                          </Badge>
                        )}
                        <code className="lab-id">{f.receiptId}</code>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            </>
          ) : (
            !error && <p className="lab-muted">Replaying…</p>
          )}
        </section>
      </div>
    </div>
  );
}
