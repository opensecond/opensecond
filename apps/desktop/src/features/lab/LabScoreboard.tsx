import type { ReactNode } from "react";
import type { LabScoreboard, LabThresholds } from "@/api/types.ts";
import { count, fixed, pct } from "./labFormat.ts";

function Tile({ label, value, detail, testId }: { label: string; value: ReactNode; detail?: ReactNode; testId?: string }) {
  return (
    <div className="lab-tile" data-testid={testId}>
      <span className="lab-tile-label">{label}</span>
      <span className="lab-tile-value">{value}</span>
      {detail && <span className="lab-tile-detail">{detail}</span>}
    </div>
  );
}

function Row({ label, value }: { label: string; value: ReactNode }) {
  return (
    <div className="lab-row">
      <span>{label}</span>
      <strong>{value}</strong>
    </div>
  );
}

type SegTone = "good" | "warn" | "quiet";
type Segment = readonly [key: string, label: string, value: number, tone: SegTone];

/** One labeled stacked bar (legend below, each segment named on hover), for the cascade's three ways. */
function SplitBar({ segments, label }: { segments: readonly Segment[]; label: string }) {
  const total = segments.reduce((sum, [, , v]) => sum + v, 0);
  return (
    <div className="lab-split">
      <div className="lab-split-bar" role="img" aria-label={`${label}: ${segments.map(([, l, v]) => `${l} ${v}`).join(", ")}`}>
        {total === 0 ? (
          <span className="lab-split-empty" />
        ) : (
          segments
            .filter(([, , v]) => v > 0)
            .map(([key, name, value, tone]) => (
              <span
                key={key}
                className={`lab-split-seg lab-split-${tone}`}
                style={{ flexGrow: value }}
                title={`${name}: ${value} (${pct(value / total)})`}
              />
            ))
        )}
      </div>
      <div className="lab-legend">
        {segments.map(([key, name, value, tone]) => (
          <span key={key} className="lab-legend-item">
            <span className={`lab-swatch lab-split-${tone}`} aria-hidden="true" />
            {name} <strong>{count(value)}</strong>
          </span>
        ))}
      </div>
    </div>
  );
}

/** The calibration cutoffs on one 0–1 axis: abstain below τ low, escalate between, accept at τ high. */
function ThresholdAxis({ t }: { t: LabThresholds }) {
  return (
    <div className="lab-axis" data-testid="lab-threshold-axis">
      <div className="lab-axis-track" aria-hidden="true">
        <span className="lab-axis-zone lab-split-quiet" style={{ width: `${t.tauLow * 100}%` }} />
        <span className="lab-axis-zone lab-split-warn" style={{ width: `${(t.tauHigh - t.tauLow) * 100}%` }} />
        <span className="lab-axis-zone lab-split-good" style={{ width: `${(1 - t.tauHigh) * 100}%` }} />
      </div>
      <div className="lab-axis-labels">
        <span style={{ left: `${t.tauLow * 100}%` }}>τ low {t.tauLow.toFixed(3)}</span>
        <span style={{ left: `${t.tauHigh * 100}%` }}>τ high {t.tauHigh.toFixed(3)}</span>
      </div>
      <div className="lab-legend">
        {(
          [
            ["quiet", "Abstain"],
            ["warn", "Escalate"],
            ["good", "Accept"],
          ] as const
        ).map(([tone, label]) => (
          <span key={tone} className="lab-legend-item">
            <span className={`lab-swatch lab-split-${tone}`} aria-hidden="true" />
            {label}
          </span>
        ))}
      </div>
    </div>
  );
}

/** Precision side by side: the gates, the equal-budget random pick, and the base rate any pick expects. */
function BaselineBars({ board }: { board: LabScoreboard }) {
  const b = board.baseline;
  const rows = [
    ["Gates", b.gatePrecision, b.gateLabeled, 1],
    ["Random pick", b.randomPrecision, b.randomLabeled, 0],
    ["Base rate", b.baseRate, board.labels.labeled, 0],
  ] as const;
  return (
    <div className="lab-bars" data-testid="lab-baseline">
      {rows.map(([label, value, n, strong]) => (
        <div key={label} className="lab-bar-row" title={`${label}: ${pct(value, 1)} on ${n} labeled`}>
          <span className="lab-bar-label">{label}</span>
          <span className="lab-bar-track">
            {value !== null && value !== undefined && (
              <span className={strong ? "lab-bar-fill lab-bar-strong" : "lab-bar-fill"} style={{ width: `${Math.max(value * 100, 1)}%` }} />
            )}
          </span>
          <span className="lab-bar-value">{pct(value, 1)}</span>
          <span className="lab-bar-n">n={n}</span>
        </div>
      ))}
    </div>
  );
}

function Card({ title, top, rows }: { title: string; top?: ReactNode; rows: ReadonlyArray<readonly [string, ReactNode]> }) {
  return (
    <section className="lab-card">
      <h3 className="lab-card-title">{title}</h3>
      {top}
      {rows.map(([label, value]) => (
        <Row key={label} label={label} value={value} />
      ))}
    </section>
  );
}

function modeStat(tok?: number | null, hit?: number | null): string {
  return `${tok === null || tok === undefined ? "—" : count(Math.round(tok))} · ${pct(hit)}`;
}

export function LabScoreboardView({ board }: { board: LabScoreboard }) {
  const { perceive, focus, beliefs, wake, compact, labels, baseline, thresholds } = board;
  const lift =
    baseline.gatePrecision !== null && baseline.gatePrecision !== undefined && baseline.baseRate !== null && baseline.baseRate !== undefined
      ? baseline.gatePrecision - baseline.baseRate
      : null;
  const tiles = [
    ["Receipts", count(board.receipts), `last ${board.days === 1 ? "24 h" : `${board.days} days`}`, "lab-tile-receipts"],
    ["Labeled agreement", pct(labels.agreement), `${count(labels.right)} right · ${count(labels.wrong)} wrong`],
    ["Precision · recall", `${pct(labels.precision)} · ${pct(labels.recall)}`, `${count(labels.labeled)} labeled decisions`],
    [
      "NO_REPLY rate",
      pct(wake.noReplyRate),
      `${count(wake.quietTurns)}/${count(wake.eventTurns)} quiet${
        wake.gated ? ` · skip ${count(wake.wouldSkip ?? 0)} (${count(wake.saved ?? 0)} ok, ${count(wake.missed ?? 0)} missed)` : ""
      }`,
    ],
  ] as const;

  return (
    <div className="lab-section" data-testid="lab-scoreboard">
      <div className="lab-tiles">
        {tiles.map(([label, value, detail, testId]) => (
          <Tile key={label} label={label} value={value} detail={detail} testId={testId} />
        ))}
      </div>

      <div className="lab-grid">
        <Card
          title="Perceive cascade"
          top={
            <SplitBar
              label="Perceive decisions"
              segments={[
                ["accept", "Accept", perceive.accept, "good"],
                ["escalate", "Escalate", perceive.escalate, "warn"],
                ["abstain", "Abstain", perceive.abstain, "quiet"],
              ]}
            />
          }
          rows={[
            ["Decisions", count(perceive.decisions)],
            ["Mean calibrated confidence", fixed(perceive.meanConfidence)],
            [
              "Mean inference latency",
              perceive.meanLatencyMs === null || perceive.meanLatencyMs === undefined ? "—" : `${Math.round(perceive.meanLatencyMs)} ms`,
            ],
            ["Saturated", count(perceive.saturated)],
          ]}
        />

        <Card
          title="Calibration thresholds"
          top={<ThresholdAxis t={thresholds} />}
          rows={[
            ["Min mutation margin", fixed(thresholds.minMutationMargin)],
            ["Calibrated on", thresholds.calibrationN > 0 ? `${count(thresholds.calibrationN)} pts` : "cost-derived"],
          ]}
        />

        <Card
          title="Focus routing"
          top={
            <SplitBar
              label="Focus routings"
              segments={[
                ["attach", "Attach", focus.attach, "good"],
                ["candidates", "New topic", focus.candidates, "warn"],
                ["abstain", "Held back", focus.abstain, "quiet"],
              ]}
            />
          }
          rows={[
            ["Focus switches", count(focus.switches)],
            ["Mean joined posterior", fixed(focus.meanPosterior)],
            [
              "Stickiness κ · attach · margin",
              `${thresholds.stickinessKappa.toFixed(2)} · ${thresholds.attachThreshold.toFixed(2)} · ${thresholds.minMargin.toFixed(2)}`,
            ],
            ["Events kept", count(focus.events)],
          ]}
        />

        <Card
          title="Beliefs (Ground + Revision)"
          rows={[
            ["Withdrawn · closed asks", `${count(beliefs.withdrawn)} · ${count(beliefs.alreadyClosed)}`],
            ["Marked stale", count(beliefs.mayBeStale)],
            ["Linked entities", count(beliefs.linkedEntities)],
            ["Slot revisions · invalidations", `${count(beliefs.revisions)} · ${count(beliefs.invalidations)}`],
            ["Active · held · contested", `${count(beliefs.activeClaims)} · ${count(beliefs.heldClaims)} · ${count(beliefs.contested)}`],
            ["Asks still watched", count(beliefs.openAsks)],
          ]}
        />

        {compact && (
          <Card
            title="Context compaction"
            rows={[
              [
                "Turns · scored · fired · acted",
                `${count(compact.turns ?? 0)} · ${count(compact.scored ?? 0)} · ${count(compact.fired ?? 0)} · ${count(compact.acted ?? 0)}`,
              ],
              ["Predicted net saving", `$${(compact.predictedSavingUsd ?? 0).toFixed(3)}`],
              ["Shadow tokens/turn · hit", modeStat(compact.shadowTokensPerTurn, compact.shadowCacheHitRate)],
              ["Active tokens/turn · hit", modeStat(compact.activeTokensPerTurn, compact.activeCacheHitRate)],
            ]}
          />
        )}

        <section className="lab-card lab-card-wide">
          <div className="lab-card-head">
            <h3 className="lab-card-title">Gates vs equal-budget random pick</h3>
            <span className="lab-muted">
              {count(baseline.budget)} acted on of {count(baseline.candidates)} decisions · seed {baseline.seed.toString(16).slice(0, 8)}
            </span>
          </div>
          <BaselineBars board={board} />
          <p className="lab-muted">
            {lift === null
              ? "Label decisions in Breakage Queue to compare against chance."
              : `Lift over chance: ${lift >= 0 ? "+" : ""}${(lift * 100).toFixed(1)} pts (random pick matches base rate).`}
          </p>
        </section>
      </div>
    </div>
  );
}
