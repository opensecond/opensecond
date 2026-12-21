import type { ReactNode } from "react";
import { CastTile, Icon, TEAMMATE_CAST, type TeammateRole } from "@/design-system/index.ts";
import { WarmTag } from "@/design-system/warm/Warm.tsx";

/** The colours a goal draws with: its teammate's disc for the ring, the crescent for the bars; grey while it drifts. */
export function goalInk(role: TeammateRole | null): { ring: string; bars: string | undefined } {
  if (!role) return { ring: "var(--eh-border-heavy)", bars: undefined };
  return { ring: TEAMMATE_CAST[role].disc, bars: TEAMMATE_CAST[role].deep };
}

/** A goal's ring (W3.1): an 84px track with its share done, and the percent inside. */
export function GoalRing({
  progress,
  color,
  label,
  size = 84,
  stroke = 8,
  testId,
}: {
  progress: number;
  color: string;
  label: string;
  size?: number;
  stroke?: number;
  testId?: string;
}) {
  const pct = Math.max(0, Math.min(1, Number.isFinite(progress) ? progress : 0));
  const r = (size - stroke) / 2;
  const c = 2 * Math.PI * r;
  return (
    <span className="w3-ring" style={{ width: size, height: size }}>
      <svg
        width={size}
        height={size}
        viewBox={`0 0 ${size} ${size}`}
        role="progressbar"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(pct * 100)}
      >
        <circle cx={size / 2} cy={size / 2} r={r} fill="none" stroke="var(--eh-selected-bg)" strokeWidth={stroke} />
        <circle
          cx={size / 2}
          cy={size / 2}
          r={r}
          fill="none"
          stroke={color}
          strokeWidth={stroke}
          strokeLinecap="round"
          strokeDasharray={c}
          strokeDashoffset={c * (1 - pct)}
          transform={`rotate(-90 ${size / 2} ${size / 2})`}
        />
      </svg>
      <b aria-hidden="true" data-testid={testId}>
        {Math.round(pct * 100)}%
      </b>
    </span>
  );
}

/** The last seven weeks as small bars; a quiet week is a short grey dash. */
export function GoalBars({ heights, color, label }: { heights: readonly number[]; color?: string; label: string }) {
  return (
    <span className="w3-bars" role="img" aria-label={label}>
      {heights.map((h, i) => (
        <i key={i} style={{ height: Math.max(3, h), ...(color && h > 3 ? { background: color } : null) }} />
      ))}
    </span>
  );
}

/** Seven bar heights (3–26px) from a weekly trend, newest last. */
export function trendBars(trend: readonly number[]): number[] {
  const last = trend.slice(-7);
  while (last.length < 7) last.unshift(0);
  const max = Math.max(...last, 0);
  return last.map((v) => (v > 0 && max > 0 ? Math.max(5, Math.round((v / max) * 26)) : 3));
}

export interface GoalFeed {
  label: string;
  onClick?: () => void;
}

/** One goal (W3.1): ring, rank and who feeds it, its title, when, what feeds it, and its last seven weeks. */
export function GoalCard({
  id,
  rank,
  title,
  when,
  fedBy,
  role,
  progress,
  bars,
  right,
  drifting,
  onOpen,
  tools,
}: {
  id: number;
  rank: number;
  title: string;
  when: string | null;
  fedBy: readonly GoalFeed[];
  role: TeammateRole | null;
  progress: number;
  bars: readonly number[];
  right: string;
  drifting?: string | null;
  onOpen?: () => void;
  tools?: ReactNode;
}) {
  const ink = goalInk(drifting ? null : role);
  return (
    <article data-testid={`goal-card-${id}`} className="wk-card w3-goal">
      {onOpen && <button type="button" aria-label={`Open ${title}`} className="w3-goal-open" onClick={onOpen} />}
      <GoalRing progress={progress} color={ink.ring} label={`${title}: ${Math.round(progress * 100)}%`} testId={`goal-percent-${id}`} />
      <div className="min-w-0 flex-1">
        <div data-testid={`goal-momentum-${id}`} className="flex items-center gap-2.5">
          <WarmTag>#{rank}</WarmTag>
          {drifting ? (
            <WarmTag tone="sun" dot>
              {drifting}
            </WarmTag>
          ) : role ? (
            <CastTile role={role} size={26} radius={8} />
          ) : null}
        </div>
        <div className="w3-goal-t">{title}</div>
        {(when || fedBy.length > 0) && (
          <div className="w3-fed" data-testid={`goal-links-${id}`}>
            {when}
            {when && fedBy.length > 0 && " · "}
            {fedBy.length > 0 && "fed by "}
            {fedBy.map((f, i) => (
              <span key={`${f.label}-${i}`}>
                {i > 0 && ", "}
                {f.onClick ? (
                  <button type="button" onClick={f.onClick}>
                    {f.label}
                  </button>
                ) : (
                  f.label
                )}
              </span>
            ))}
          </div>
        )}
        <div className="mt-3.5 flex items-center justify-between gap-3">
          <GoalBars heights={bars} color={ink.bars} label={`${title}: the last seven weeks`} />
          <span className="wk-sm font-medium">{right}</span>
        </div>
      </div>
      {tools && <div className="w3-goal-tools">{tools}</div>}
    </article>
  );
}

/** A small icon action on a goal card (Edit, Drop), shown on hover and focus. */
export function GoalTool({ label, icon, onClick }: { label: string; icon: "edit" | "trash"; onClick: () => void }) {
  return (
    <button type="button" aria-label={label} title={label} className="w3-icon-btn relative z-[1]" onClick={onClick}>
      <Icon name={icon} aria-hidden="true" className="h-3.5 w-3.5" />
    </button>
  );
}
