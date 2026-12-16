import type { ReactNode } from "react";
import { cn } from "../utils/cn.ts";

const BOX = {
  lg: "h-12 w-12 rounded-[var(--eh-radius-md)]",
  row: "h-11 w-11 rounded-[var(--eh-radius-md)]",
  md: "h-[38px] w-[38px] rounded-[10px]",
  sm: "h-9 w-9 rounded-[var(--eh-radius-sm)]",
  xs: "h-[34px] w-[34px] rounded-[var(--eh-radius-sm)]",
} as const;
const GLYPH = { lg: "h-6 w-6", row: "h-[22px] w-[22px]", md: "h-5 w-5", sm: "h-[18px] w-[18px]", xs: "h-[18px] w-[18px]" } as const;

export interface LogoTileProps {
  /** A brand logo's URL; `mono` paints it in the ink so one-colour marks follow the theme. */
  src?: string;
  mono?: boolean;
  /** Anything else to centre in the tile (an Icon, a "+"), when there is no logo. */
  children?: ReactNode;
  size?: keyof typeof BOX;
  className?: string;
}

/** A brand mark on the raised well: the canvas mark tile of Plan Cards, Connection Tiles and List Rows. */
export function LogoTile({ src, mono, children, size = "lg", className }: LogoTileProps) {
  return (
    <span className={cn("grid shrink-0 place-items-center bg-[var(--eh-surface-raised)] text-[var(--eh-text)]", BOX[size], className)}>
      {src ? (
        mono ? (
          <span className={cn("block bg-current", GLYPH[size])} style={{ mask: `url("${src}") center / contain no-repeat` }} />
        ) : (
          <img src={src} alt="" className={cn("block", GLYPH[size])} />
        )
      ) : (
        children
      )}
    </span>
  );
}
