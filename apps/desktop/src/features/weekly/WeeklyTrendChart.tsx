import { useMemo } from "react";

export interface WeeklyTrendChartProps {
  weeks: readonly number[];
  weekStarts?: readonly string[] | null;
  since?: string | null;
}

function formatWeekLabel(dayIso: string | undefined, isLast: boolean): string {
  if (isLast) return "This wk";
  if (!dayIso) return "";
  const [y, m, day] = dayIso.split("-").map((p) => Number.parseInt(p, 10));
  if (y === undefined || m === undefined || day === undefined || !Number.isFinite(y) || !Number.isFinite(m) || !Number.isFinite(day)) {
    return dayIso;
  }
  const d = new Date(y, m - 1, day);
  return d.toLocaleDateString(undefined, { day: "numeric", month: "short" });
}

/** Crisp SVG 8-week throughput visualization using semantic `--eh-*` theme tokens. */
export function WeeklyTrendChart({ weeks, weekStarts, since }: WeeklyTrendChartProps) {
  const entries = useMemo(() => {
    const out: Array<{ count: number; label: string; isLast: boolean }> = [];
    const total = weeks.length;
    for (let i = 0; i < total; i += 1) {
      const start = weekStarts?.[i];
      if (since && start) {
        const startDate = new Date(`${start}T00:00:00`);
        startDate.setDate(startDate.getDate() + 7);
        const sinceDate = new Date(`${since}T00:00:00`);
        if (startDate <= sinceDate) continue;
      }
      out.push({
        count: weeks[i] ?? 0,
        label: formatWeekLabel(start, i === total - 1),
        isLast: i === total - 1,
      });
    }
    return out;
  }, [weeks, weekStarts, since]);

  if (entries.length === 0) return null;

  const width = 620;
  const height = 160;
  const padX = 28;
  const padTop = 20;
  const padBottom = 32;
  const chartH = height - padTop - padBottom;
  const maxVal = Math.max(1, ...entries.map((e) => e.count));
  const slotW = (width - padX * 2) / entries.length;
  const barW = Math.min(36, Math.max(16, slotW * 0.56));

  const points = entries.map((e, idx) => {
    const cx = padX + idx * slotW + slotW / 2;
    const barH = Math.max(4, (e.count / maxVal) * chartH);
    const y = padTop + (chartH - barH);
    return { ...e, cx, y, barH };
  });

  const polylinePoints = points.map((p) => `${p.cx.toFixed(1)},${p.y.toFixed(1)}`).join(" ");

  return (
    <div className="w-full">
      <svg
        viewBox={`0 0 ${width} ${height}`}
        className="h-[172px] w-full overflow-visible"
        role="img"
        aria-label="8-week completion trend chart"
      >
        {[0.25, 0.5, 0.75, 1].map((frac) => {
          const y = padTop + chartH * (1 - frac);
          return (
            <line
              key={frac}
              x1={padX}
              x2={width - padX}
              y1={y}
              y2={y}
              stroke="var(--eh-border-subtle)"
              strokeDasharray="3 4"
              strokeWidth={1}
            />
          );
        })}

        {points.map((p, idx) => (
          <g key={`${p.label}-${idx}`}>
            <rect
              x={p.cx - barW / 2}
              y={p.y}
              width={barW}
              height={p.barH}
              rx={5}
              fill={p.isLast ? "var(--eh-text)" : "var(--eh-selected-bg)"}
              stroke={p.isLast ? "var(--eh-text)" : "var(--eh-border)"}
              strokeWidth={1}
            >
              <title>{`${p.label}: ${p.count} finished`}</title>
            </rect>
            <text
              x={p.cx}
              y={p.y - 6}
              textAnchor="middle"
              fontSize={10.5}
              fontWeight={p.isLast ? 700 : 500}
              fill={p.isLast ? "var(--eh-text)" : "var(--eh-text-muted)"}
            >
              {p.count}
            </text>
            <text
              x={p.cx}
              y={height - 10}
              textAnchor="middle"
              fontSize={10.5}
              fontWeight={p.isLast ? 600 : 400}
              fill={p.isLast ? "var(--eh-text)" : "var(--eh-text-faint)"}
            >
              {p.label}
            </text>
          </g>
        ))}

        {points.length > 1 && (
          <polyline
            fill="none"
            stroke="var(--eh-info)"
            strokeWidth={1.75}
            strokeLinecap="round"
            strokeLinejoin="round"
            points={polylinePoints}
          />
        )}
      </svg>
    </div>
  );
}
