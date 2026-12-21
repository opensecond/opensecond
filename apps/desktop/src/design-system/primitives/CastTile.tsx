import type { CSSProperties } from "react";
import { TEAMMATE_CAST, type BotHairstyle, type BotHairstyleCode, type TeammateRole } from "../theme/cast.ts";
import { cn } from "../utils/cn.ts";
import { TeammateAvatar, type TeammateState } from "./TeammateAvatar.tsx";

/**
 * Optical height share of a character inside a square tile: all official silhouettes share a centered r=35 disc and
 * ~86-unit height, so one uniform scale frames every role evenly.
 */
const SINGLE_HEIGHT_SHARE = 0.82;
const CHARACTER_HEIGHT_UNITS = 86;
const DRAWING_WIDTH = 128;
const OPTICAL_CENTER_Y = -8.5;
const VIEW_BOX_MIN_Y = -72;

function facePlacement(tile: number, heightShare: number, cx = 0.5, cy = 0.5): { style: CSSProperties; width: number } {
  const scale = (tile * heightShare) / CHARACTER_HEIGHT_UNITS;
  const width = DRAWING_WIDTH * scale;
  return {
    width,
    style: {
      position: "absolute",
      left: `${tile * cx - (DRAWING_WIDTH / 2) * scale}px`,
      top: `${tile * cy - (OPTICAL_CENTER_Y - VIEW_BOX_MIN_Y) * scale}px`,
    },
  };
}

/** A teammate's tile tint: its colour washed into the tile ground (the wash is off by night). */
export function castTileBackground(role: TeammateRole): string {
  return `color-mix(in srgb, ${TEAMMATE_CAST[role].disc} var(--eh-cast-tint), var(--eh-cast-tile))`;
}

export interface CastTileProps {
  role: TeammateRole;
  hairstyle?: BotHairstyle | BotHairstyleCode;
  hands?: boolean;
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
  hairstyle,
  hands,
  state = "idle",
  size = 40,
  radius,
  name,
  decorative = true,
  className,
  "data-testid": testId,
}: CastTileProps) {
  const placement = facePlacement(size, SINGLE_HEIGHT_SHARE);
  return (
    <span
      data-testid={testId}
      data-role={role}
      style={{ width: size, height: size, borderRadius: radius ?? Math.round(size * 0.3), background: castTileBackground(role) }}
      className={cn("relative inline-block shrink-0 overflow-hidden", className)}
    >
      <span style={placement.style}>
        <TeammateAvatar
          role={role}
          hairstyle={hairstyle}
          hands={hands}
          state={state}
          size={placement.width}
          name={name}
          decorative={decorative}
          data-testid={testId ? `${testId}-face` : undefined}
        />
      </span>
    </span>
  );
}

/** Where each face sits in a group tile of two or three, and its height share. */
const GROUP_LAYOUT: Readonly<Record<2 | 3, readonly { cx: number; cy: number; share: number }[]>> = {
  2: [
    { cx: 0.33, cy: 0.37, share: 0.52 },
    { cx: 0.67, cy: 0.65, share: 0.52 },
  ],
  3: [
    { cx: 0.5, cy: 0.32, share: 0.48 },
    { cx: 0.27, cy: 0.68, share: 0.45 },
    { cx: 0.73, cy: 0.68, share: 0.45 },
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
        const placement = facePlacement(size, at.share, at.cx, at.cy);
        return (
          <span key={`${role}-${i}`} style={placement.style}>
            <TeammateAvatar role={role} size={placement.width} decorative />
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
