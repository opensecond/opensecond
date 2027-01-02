import { useAgentsRuntime } from "@/plugins/agents/agentsRouteIds.ts";
import { TEAMMATE_CAST, type TeammateRole } from "../theme/castPalette.ts";
import { cn } from "../utils/cn.ts";

/** A teammate's tile tint: its colour washed into the tile ground (the wash is off by night). */
export function castTileBackground(role: TeammateRole): string {
  return `color-mix(in srgb, ${TEAMMATE_CAST[role].disc} var(--eh-cast-tint), var(--eh-cast-tile))`;
}

export interface CastTileProps {
  role: TeammateRole;
  state?: "idle" | "working" | "waiting" | "happy" | "resting";
  /** The tile's side in px. */
  size?: number;
  /** Corner radius in px (defaults to 30% of the side). */
  radius?: number;
  /** The teammate's name, for its label; leave out with `decorative` when the name is written beside it. */
  name?: string;
  decorative?: boolean;
  className?: string;
  "data-testid"?: string;
}

/**
 * Lightweight Core avatar tile. When the optional `agents` extension is enabled and loaded,
 * upgrades automatically to `@opensecond/ext-agents/desktop`'s official Hair Bot `CastTile`.
 * When `agents` is off (Minimal Core default), renders a crisp zero-SVG-hair fallback.
 */
export function CastTile({
  role,
  state = "idle",
  size = 40,
  radius,
  name,
  decorative = true,
  className,
  "data-testid": testId,
}: CastTileProps) {
  const agentsRuntime = useAgentsRuntime();
  if (agentsRuntime) {
    const RichCastTile = agentsRuntime.CastTile;
    return (
      <RichCastTile
        role={role}
        state={state}
        size={size}
        radius={radius}
        name={name}
        decorative={decorative}
        className={className}
        data-testid={testId}
      />
    );
  }
  const member = TEAMMATE_CAST[role];
  const letter = (name?.trim() || member.label).slice(0, 1).toUpperCase();
  const label = name?.trim() || member.label;
  return (
    <span
      role={decorative ? undefined : "img"}
      aria-label={decorative ? undefined : label}
      aria-hidden={decorative ? true : undefined}
      data-testid={testId}
      data-role={role}
      style={{
        width: size,
        height: size,
        borderRadius: radius ?? Math.round(size * 0.3),
        background: castTileBackground(role),
        color: member.deep,
        fontSize: Math.max(10, Math.round(size * 0.42)),
      }}
      className={cn("inline-grid shrink-0 place-items-center overflow-hidden font-semibold select-none", className)}
    >
      {letter}
    </span>
  );
}

/** A channel's tile: two or three role badges together when `agents` is off, or rich Hair Bot group tile when enabled. */
export function CastGroupTile({
  roles,
  size = 40,
  radius,
  className,
}: {
  roles: readonly TeammateRole[];
  size?: number;
  radius?: number;
  className?: string;
}) {
  const agentsRuntime = useAgentsRuntime();
  if (agentsRuntime) {
    const RichGroupTile = agentsRuntime.CastGroupTile;
    return <RichGroupTile roles={roles} size={size} radius={radius} className={className} />;
  }
  const shown = roles.slice(0, 3);
  if (shown.length === 1) return <CastTile role={shown[0]!} size={size} radius={radius} className={className} />;
  const dotSize = Math.max(6, Math.round(size * 0.24));
  return (
    <span
      aria-hidden="true"
      style={{ width: size, height: size, borderRadius: radius ?? Math.round(size * 0.3) }}
      className={cn("inline-flex shrink-0 items-center justify-center gap-0.5 overflow-hidden bg-[var(--eh-tile)]", className)}
    >
      {shown.map((role, i) => (
        <span
          key={`${role}-${i}`}
          style={{ width: dotSize, height: dotSize, backgroundColor: TEAMMATE_CAST[role].disc }}
          className="rounded-full"
        />
      ))}
    </span>
  );
}

/** A person's tile: their initials on the quiet tile ground. */
export function InitialsTile({ name, size = 40, radius, className }: { name: string; size?: number; radius?: number; className?: string }) {
  const initials = name
    .split(/\s+/)
    .filter(Boolean)
    .slice(0, 2)
    .map((w) => w[0]!.toUpperCase())
    .join("");
  return (
    <span
      aria-hidden="true"
      style={{ width: size, height: size, borderRadius: radius ?? Math.round(size * 0.3), fontSize: Math.round(size * 0.35) }}
      className={cn("grid shrink-0 place-items-center bg-[var(--eh-tile)] font-semibold text-[var(--eh-text-muted)]", className)}
    >
      {initials}
    </span>
  );
}
