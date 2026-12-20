import type { CSSProperties } from "react";
import { TEAMMATE_CAST, type TeammateRole } from "../theme/cast.ts";
import { cn } from "../utils/cn.ts";
import { TeammateAvatar, type TeammateState } from "./TeammateAvatar.tsx";

/**
 * How wide each character's face sits in its tile, as a share of the tile (W1): the Coder's wide crescents fill more of
 * it, the Scout's tall one less.
 */
const FACE_SHARE: Readonly<Record<TeammateRole, number>> = { lead: 0.7, coder: 0.8, scout: 0.6, everyday: 0.68, guard: 0.66 };
/** The drawing is 128 wide around a 92-wide face, with its disc a little left of the middle. */
const DRAWING_PER_FACE = 128 / 92;
const DISC_NUDGE = 8 / 92;

function facePlacement(tile: number, share: number, cx = 0.5, cy = 0.5): CSSProperties {
  const face = tile * share;
  const drawing = face * DRAWING_PER_FACE;
  return {
    position: "absolute",
    left: `${tile * cx + face * DISC_NUDGE - drawing / 2}px`,
    top: `${tile * cy - (drawing * 72) / 128}px`,
  };
}

/** A teammate's tile tint: its colour washed into the tile ground (the wash is off by night). */
export function castTileBackground(role: TeammateRole): string {
  return `color-mix(in srgb, ${TEAMMATE_CAST[role].disc} var(--eh-cast-tint), var(--eh-cast-tile))`;
}

export interface CastTileProps {
  role: TeammateRole;
  state?: TeammateState;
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
 * One teammate in a rounded tile tinted with its colour, as the sidebar, the header and chat turns show it. The face is
 * always a `TeammateAvatar`; this only frames it.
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
  const face = size * FACE_SHARE[role];
  return (
    <span
      data-testid={testId}
      data-role={role}
      style={{ width: size, height: size, borderRadius: radius ?? Math.round(size * 0.3), background: castTileBackground(role) }}
      className={cn("relative inline-block shrink-0 overflow-hidden", className)}
    >
      <span style={facePlacement(size, FACE_SHARE[role])}>
        <TeammateAvatar
          role={role}
          state={state}
          size={face * DRAWING_PER_FACE}
          name={name}
          decorative={decorative}
          data-testid={testId ? `${testId}-face` : undefined}
        />
      </span>
    </span>
  );
}

/** Where each face sits in a group tile of two or three, and how wide (W1). */
const GROUP_LAYOUT: Readonly<Record<2 | 3, readonly { cx: number; cy: number; share: number }[]>> = {
  2: [
    { cx: 0.32, cy: 0.36, share: 0.5 },
    { cx: 0.68, cy: 0.64, share: 0.5 },
  ],
  3: [
    { cx: 0.5, cy: 0.3, share: 0.49 },
    { cx: 0.28, cy: 0.68, share: 0.44 },
    { cx: 0.72, cy: 0.68, share: 0.44 },
  ],
};

/** A channel's tile: two or three of its teammates' faces together on the quiet tile ground. */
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
  const shown = roles.slice(0, 3);
  if (shown.length === 1) return <CastTile role={shown[0]!} size={size} radius={radius} className={className} />;
  const layout = GROUP_LAYOUT[shown.length === 2 ? 2 : 3];
  return (
    <span
      aria-hidden="true"
      style={{ width: size, height: size, borderRadius: radius ?? Math.round(size * 0.3) }}
      className={cn("relative inline-block shrink-0 overflow-hidden bg-[var(--eh-tile)]", className)}
    >
      {shown.map((role, i) => {
        const at = layout[i]!;
        const share = at.share * (FACE_SHARE[role] / FACE_SHARE.lead);
        return (
          <span key={`${role}-${i}`} style={facePlacement(size, share, at.cx, at.cy)}>
            <TeammateAvatar role={role} size={size * share * DRAWING_PER_FACE} decorative />
          </span>
        );
      })}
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
