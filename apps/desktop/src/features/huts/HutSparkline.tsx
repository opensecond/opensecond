import { useMemo } from "react";
import type { MachinePoint } from "@/api/types.ts";

function formatGib(bytes: number): string {
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(1)} GB`;
}

function isFiniteNum(value: number | null | undefined): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

function buildPolylineSegments(points: readonly { x: number; y: number | null }[]): {
  paths: string[];
  singles: { x: number; y: number }[];
} {
  const paths: string[] = [];
  const singles: { x: number; y: number }[] = [];
  let current: { x: number; y: number }[] = [];

  const flush = () => {
    if (current.length === 1) {
      singles.push(current[0]!);
    } else if (current.length > 1) {
      paths.push(current.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(" "));
    }
    current = [];
  };

  for (const pt of points) {
    if (!Number.isFinite(pt.x) || pt.y === null || !Number.isFinite(pt.y)) {
      flush();
    } else {
      current.push({ x: pt.x, y: pt.y });
    }
  }
  flush();
  return { paths, singles };
}

export interface HutSparklineProps {
  history: readonly MachinePoint[];
  memTotalBytes?: number | null;
  cpuCores?: number | null;
}

/** 24-hour CPU and free memory telemetry sparkline. */
export function HutSparkline({ history, memTotalBytes, cpuCores }: HutSparklineProps) {
  const computed = useMemo(() => {
    const timed = history
      .map((pt) => {
        const ms = pt.at ? new Date(pt.at).getTime() : Number.NaN;
        return Number.isFinite(ms) ? { pt, ms } : null;
      })
      .filter((entry): entry is { pt: MachinePoint; ms: number } => entry !== null);

    if (timed.length < 2) return null;

    const width = 460;
    const height = 44;
    const maxAt = Math.max(...timed.map((h) => h.ms));
    const minAt = maxAt - 24 * 3_600_000;
    const span = Math.max(1, maxAt - minAt);
    const totalBytes = isFiniteNum(memTotalBytes) && memTotalBytes > 0 ? memTotalBytes : 0;
    const availValues = timed.map((h) => h.pt.memAvail).filter(isFiniteNum);
    const maxAvail = Math.max(totalBytes, ...availValues, 1);
    const validCores = isFiniteNum(cpuCores) && cpuCores > 0 ? cpuCores : null;

    const memRaw = timed.map(({ pt, ms }) => {
      const t = (ms - minAt) / span;
      const x = Math.max(0, Math.min(1, t)) * width;
      const share = isFiniteNum(pt.memAvail) ? Math.max(0, Math.min(1, pt.memAvail / maxAvail)) : null;
      return { x, y: share === null ? null : height - 4 - share * (height - 8) };
    });

    const cpuRaw = timed.map(({ pt, ms }) => {
      const t = (ms - minAt) / span;
      const x = Math.max(0, Math.min(1, t)) * width;
      const pct = isFiniteNum(pt.cpu) ? pt.cpu : isFiniteNum(pt.load) && validCores !== null ? pt.load / validCores : null;
      const clamped = pct === null ? null : Math.max(0, Math.min(1, pct));
      return { x, y: clamped === null ? null : height - 4 - clamped * (height - 8) };
    });

    const mem = buildPolylineSegments(memRaw);
    const cpu = buildPolylineSegments(cpuRaw);
    const leastFree = availValues.length > 0 ? Math.min(...availValues) : null;

    if (mem.paths.length === 0 && mem.singles.length === 0 && cpu.paths.length === 0 && cpu.singles.length === 0 && leastFree === null) {
      return null;
    }

    return {
      width,
      height,
      mem,
      cpu,
      leastFree,
    };
  }, [history, memTotalBytes, cpuCores]);

  if (!computed) return null;

  return (
    <div className="flex flex-col gap-1.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-2.5">
      <div className="flex items-center justify-between text-caption">
        <span className="font-semibold text-[var(--eh-text)]">Last 24 h</span>
        <div className="flex items-center gap-3 text-micro text-[var(--eh-text-muted)]">
          <span className="inline-flex items-center gap-1">
            <span className="h-1.5 w-3 rounded-full bg-[var(--eh-success)]" />
            Memory free
          </span>
          <span className="inline-flex items-center gap-1">
            <span className="h-1.5 w-3 rounded-full bg-[var(--eh-info)]" />
            CPU
          </span>
        </div>
      </div>

      <svg
        viewBox={`0 0 ${computed.width} ${computed.height}`}
        className="h-11 w-full rounded-[var(--eh-radius-sm)] bg-[var(--eh-bg)]"
        role="img"
        aria-label="24-hour memory free and CPU trend"
      >
        {computed.mem.paths.map((pts, i) => (
          <polyline
            key={`m-${i}`}
            fill="none"
            stroke="var(--eh-success)"
            strokeWidth={1.6}
            strokeLinecap="round"
            strokeLinejoin="round"
            points={pts}
          />
        ))}
        {computed.cpu.paths.map((pts, i) => (
          <polyline
            key={`c-${i}`}
            fill="none"
            stroke="var(--eh-info)"
            strokeWidth={1.3}
            strokeLinecap="round"
            strokeLinejoin="round"
            points={pts}
          />
        ))}
        {computed.mem.singles.map((s, i) => (
          <circle key={`ms-${i}`} cx={s.x} cy={s.y} r={1.5} fill="var(--eh-success)" />
        ))}
        {computed.cpu.singles.map((s, i) => (
          <circle key={`cs-${i}`} cx={s.x} cy={s.y} r={1.5} fill="var(--eh-info)" />
        ))}
      </svg>

      {computed.leastFree !== null && (
        <div className="text-micro tabular-nums text-[var(--eh-text-faint)]">Least free memory: {formatGib(computed.leastFree)}</div>
      )}
    </div>
  );
}
