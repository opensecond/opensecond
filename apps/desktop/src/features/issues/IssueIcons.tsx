import { CastTile, cn, type TeammateRole } from "@/design-system/index.ts";
import { ringArcPaths, type RingIssueState, type TeammateRingSummary } from "./ringsModel.ts";
import "./rings.css";

export interface DesktopGroupFace {
  id: string;
  name: string;
  role: TeammateRole;
}

const GROUP_FACE_SLOTS: Readonly<Record<1 | 2 | 3 | 4, readonly { left: number; top: number; size: number }[]>> = {
  1: [{ left: 0.1379, top: 0.1379, size: 0.7241 }],
  2: [
    { left: 0.0665, top: 0.2596, size: 0.4981 },
    { left: 0.4354, top: 0.2596, size: 0.4981 },
  ],
  3: [
    { left: 0.2842, top: 0.0761, size: 0.4317 },
    { left: 0.1204, top: 0.4382, size: 0.4317 },
    { left: 0.448, top: 0.4382, size: 0.4317 },
  ],
  4: [
    { left: 0.1625, top: 0.1484, size: 0.3819 },
    { left: 0.4556, top: 0.1484, size: 0.3819 },
    { left: 0.1625, top: 0.4915, size: 0.3819 },
    { left: 0.4556, top: 0.4915, size: 0.3819 },
  ],
};

/**
 * Circular group avatar showing up to 4 teammate faces (or `#` when empty) inside the same segmented
 * issue ring geometry as iPhone's `GroupAvatar.tsx` (48px ringed in sidebar, 28px unringed in header).
 */
export function DesktopGroupAvatar({
  faces,
  states = [],
  size = 48,
  showRing = true,
  className,
  "data-testid": testId,
}: {
  faces: readonly DesktopGroupFace[];
  states?: readonly RingIssueState[];
  size?: number;
  showRing?: boolean;
  className?: string;
  "data-testid"?: string;
}) {
  const shown = faces.slice(0, 4);
  const count = shown.length as 0 | 1 | 2 | 3 | 4;
  const radius = 27;
  const circumference = 2 * Math.PI * radius;
  const ordered = [...states].slice(0, 12);
  const n = ordered.length;
  const gap = n > 1 ? Math.min(radius * 0.27, (circumference / n) * 0.35) : 0;
  const stageScale = showRing ? 1 : 58 / 46;
  const stageSize = size * stageScale;
  const offset = (size - stageSize) / 2;
  const strokeColor = (st: RingIssueState) =>
    st === "needs" ? "var(--eh-ring-needs)" : st === "moving" ? "var(--eh-success)" : "var(--eh-text-faint)";

  return (
    <span
      data-testid={testId}
      aria-hidden="true"
      style={{ width: size, height: size }}
      className={cn("relative inline-block shrink-0", className)}
    >
      {showRing && (
        <svg viewBox="0 0 58 58" className="pointer-events-none absolute inset-0 h-full w-full -rotate-90 overflow-visible">
          {n === 0 ? (
            <circle cx={29} cy={29} r={radius} fill="none" stroke="var(--eh-border)" strokeWidth={3} />
          ) : (
            ordered.map((st, idx) => (
              <circle
                key={`${st}-${idx}`}
                cx={29}
                cy={29}
                r={radius}
                fill="none"
                stroke={strokeColor(st)}
                strokeWidth={3}
                strokeLinecap="round"
                strokeDasharray={n > 1 ? `${circumference / n - gap} ${circumference}` : undefined}
                strokeDashoffset={n > 1 ? -((idx * circumference) / n + gap / 2) : undefined}
                opacity={st === "waiting" || st === "paused" ? 0.38 : 1}
              />
            ))
          )}
        </svg>
      )}
      {count === 0 ? (
        <span
          className="absolute inset-0 grid place-items-center font-semibold text-[var(--eh-text-faint)]"
          style={{ fontSize: Math.round(stageSize * 0.38) }}
        >
          #
        </span>
      ) : (
        GROUP_FACE_SLOTS[count].map((slot, idx) => {
          const face = shown[idx]!;
          const faceSize = stageSize * slot.size;
          return (
            <span
              key={face.id}
              style={{
                position: "absolute",
                left: offset + stageSize * slot.left,
                top: offset + stageSize * slot.top,
                width: faceSize,
                height: faceSize,
              }}
              className="overflow-hidden rounded-full"
            >
              <CastTile role={face.role} size={Math.max(10, Math.round(faceSize))} radius={999} />
            </span>
          );
        })
      )}
    </span>
  );
}

/** Concentric Sky emblem representing `# issues` (matches desktop prototype TDGZESJv1Y). */
export function IssueEmblem({ size = 22, className }: { size?: number; className?: string }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeLinecap="round"
      aria-hidden="true"
      className={cn("eh-iss-emblem", className)}
    >
      <circle cx="12" cy="12" r="9" strokeWidth="2" strokeDasharray="14.6 4.25" />
      <circle cx="12" cy="12" r="3.4" fill="currentColor" stroke="none" />
    </svg>
  );
}

/** 16×16 issue status glyph: amber `!` (needs you), green half-circle (working), dotted grey (up next), or check (done). */
export function IssueStatusGlyph({ state, className }: { state: RingIssueState | "done"; className?: string }) {
  if (state === "done") {
    return (
      <svg
        width={16}
        height={16}
        viewBox="0 0 256 256"
        fill="currentColor"
        aria-hidden="true"
        className={cn("h-4 w-4 shrink-0 text-[var(--eh-text-faint)]", className)}
      >
        <path d="M173.66,98.34a8,8,0,0,1,0,11.32l-56,56a8,8,0,0,1-11.32,0l-24-24a8,8,0,0,1,11.32-11.32L112,148.69l50.34-50.35A8,8,0,0,1,173.66,98.34ZM232,128A104,104,0,1,1,128,24,104.11,104.11,0,0,1,232,128Zm-16,0a88,88,0,1,0-88,88A88.1,88.1,0,0,0,216,128Z" />
      </svg>
    );
  }
  const tone =
    state === "needs" ? "text-[var(--eh-ring-needs)]" : state === "moving" ? "text-[var(--eh-success)]" : "text-[var(--eh-text-faint)]";
  return (
    <svg
      width={16}
      height={16}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      data-state={state}
      aria-hidden="true"
      className={cn("h-4 w-4 shrink-0", tone, className)}
    >
      {state === "needs" ? (
        <>
          <circle cx="8" cy="8" r="6.6" fill="currentColor" stroke="none" />
          <path d="M8 4.7v3.9M8 11.2v.1" stroke="var(--eh-surface-popover)" strokeWidth="1.8" strokeLinecap="round" />
        </>
      ) : state === "moving" ? (
        <>
          <circle cx="8" cy="8" r="5.8" strokeWidth="1.6" />
          <path d="M8 4.6a3.4 3.4 0 0 1 0 6.8z" fill="currentColor" stroke="none" />
        </>
      ) : state === "paused" ? (
        <>
          <circle cx="8" cy="8" r="6" strokeWidth="1.4" strokeDasharray="2.2 2.5" />
          <path d="M6.6 5.7v4.6M9.4 5.7v4.6" strokeWidth="1.5" strokeLinecap="round" />
        </>
      ) : (
        <circle cx="8" cy="8" r="6" strokeWidth="1.4" strokeDasharray="2.2 2.5" />
      )}
    </svg>
  );
}

export interface TeammateFaceRingProps {
  role: TeammateRole;
  name: string;
  ring: TeammateRingSummary | null | undefined;
  size?: "md" | "sm";
  interactive?: boolean;
  expanded?: boolean;
  onClick?: () => void;
  "data-testid"?: string;
}

/**
 * Round teammate avatar wearing their segmented issue status ring on the sidebar and Peek card.
 * Channels and `# issues` remain square tiles; only teammates wear circular faces with rings.
 */
export function TeammateFaceRing({
  role,
  name,
  ring,
  size = "md",
  interactive = false,
  expanded = false,
  onClick,
  "data-testid": testId,
}: TeammateFaceRingProps) {
  const states = (ring?.issues ?? []).map((issue) => issue.state);
  const arcs = ringArcPaths(states);
  const tileSize = size === "sm" ? 32 : 37;
  const countsText = ring?.countsText ?? "Nothing open";
  const ariaLabel = `${name}'s issues: ${countsText}`;

  const inner = (
    <>
      <svg className="eh-ring-arcs" viewBox="0 0 48 48" aria-hidden="true">
        {arcs.length === 0 ? (
          <path className="eh-ring-arc-none" d="M24 2A22 22 0 1 1 23.99 2" />
        ) : (
          arcs.map((arc, idx) => <path key={`${arc.state}-${idx}`} className={`eh-ring-arc-${arc.state}`} d={arc.d} />)
        )}
      </svg>
      <span className="eh-ring-face" style={{ width: tileSize, height: tileSize }}>
        <CastTile role={role} size={tileSize} radius={999} />
      </span>
    </>
  );

  const cls = cn("eh-ring", size === "sm" && "eh-ring-sm");

  if (!interactive) {
    return (
      <span data-testid={testId} className={cls}>
        {inner}
      </span>
    );
  }

  return (
    <button
      type="button"
      data-ring-button="true"
      data-testid={testId}
      aria-haspopup="dialog"
      aria-expanded={expanded}
      aria-label={ariaLabel}
      title={countsText}
      onClick={(e) => {
        e.stopPropagation();
        onClick?.();
      }}
      className={cls}
    >
      {inner}
    </button>
  );
}
