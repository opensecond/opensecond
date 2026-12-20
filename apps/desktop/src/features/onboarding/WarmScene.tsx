import { useId } from "react";
import { scenePalette, type ScenePalette } from "@/design-system/index.ts";
import { cn, useTheme } from "@/design-system/index.ts";

export type { SceneMode } from "@/design-system/index.ts";
import type { SceneMode } from "@/design-system/index.ts";

interface SceneProps {
  mode: SceneMode;
  className?: string;
  /** How the drawing fills its box: `slice` crops to fill (backgrounds), `meet` shows it whole. */
  fit?: "slice" | "meet";
}

function Sky({ p, id }: { p: ScenePalette; id: string }) {
  return (
    <>
      <defs>
        <linearGradient id={`${id}-sky`} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor={p.skyTop} />
          <stop offset="1" stopColor={p.skyBottom} />
        </linearGradient>
        <radialGradient id={`${id}-haze`}>
          <stop offset="0" stopColor={p.orbHaze} stopOpacity="0.7" />
          <stop offset="1" stopColor={p.orbHaze} stopOpacity="0" />
        </radialGradient>
      </defs>
      <rect width="1200" height="900" fill={`url(#${id}-sky)`} />
    </>
  );
}

/** The eclipse in the sky: a disc with its crescent, in a soft haze. */
function Orb({ p, id, x, y, r }: { p: ScenePalette; id: string; x: number; y: number; r: number }) {
  return (
    <g>
      <circle cx={x} cy={y} r={r * 2.8} fill={`url(#${id}-haze)`} />
      <circle cx={x} cy={y} r={r * 1.9} fill={p.orbHaze} opacity="0.25" />
      <path
        d={`M${x + r * 0.55} ${y - r}A${r} ${r} 0 0 1 ${x + r * 0.55} ${y + r}A${r * 1.25} ${r * 1.25} 0 0 0 ${x + r * 0.55} ${y - r}Z`}
        fill={p.orbCrescent}
        transform={`translate(${r * 0.35} 0)`}
      />
      <circle cx={x} cy={y} r={r} fill={p.orb} />
    </g>
  );
}

function Cloud({ x, y, s, fill }: { x: number; y: number; s: number; fill: string }) {
  return (
    <g transform={`translate(${x} ${y}) scale(${s})`} fill={fill}>
      <rect x="-60" y="0" width="120" height="40" rx="20" />
      <circle cx="-14" cy="2" r="30" />
      <circle cx="22" cy="10" r="22" />
    </g>
  );
}

const STARS: readonly [number, number, number][] = [
  [120, 90, 2.2],
  [260, 160, 1.6],
  [380, 70, 2],
  [520, 140, 1.4],
  [640, 60, 2.4],
  [760, 190, 1.5],
  [880, 100, 1.8],
  [1010, 170, 1.4],
  [1120, 80, 2.1],
  [190, 250, 1.3],
  [450, 230, 1.6],
  [990, 260, 1.5],
  [700, 280, 1.2],
];

function House({
  x,
  y,
  s,
  wall,
  side,
  roof,
  door,
  window: win,
  chimney,
}: {
  x: number;
  y: number;
  s: number;
  wall: string;
  side: string;
  roof: string;
  door: string;
  window: string;
  chimney?: { fill: string; smoke: string };
}) {
  return (
    <g transform={`translate(${x} ${y}) scale(${s})`}>
      {chimney && (
        <>
          <rect x="40" y="-112" width="16" height="40" fill={chimney.fill} />
          <circle cx="48" cy="-128" r="7" fill={chimney.smoke} />
          <circle cx="50" cy="-146" r="6" fill={chimney.smoke} />
        </>
      )}
      <rect x="-70" y="-60" width="140" height="120" fill={wall} />
      <rect x="40" y="-60" width="30" height="120" fill={side} />
      <path d="M-86 -52 L0 -130 L86 -52" fill="none" stroke={roof} strokeWidth="20" strokeLinecap="round" strokeLinejoin="round" />
      <circle cx="0" cy="-80" r="13" fill={win} />
      <rect x="-48" y="0" width="34" height="60" rx="17" fill={door} />
      <rect x="6" y="-10" width="40" height="40" rx="4" fill={win} />
    </g>
  );
}

function DomeHouse({ x, y, s, p }: { x: number; y: number; s: number; p: ScenePalette }) {
  return (
    <g transform={`translate(${x} ${y}) scale(${s})`}>
      <rect x="-60" y="-40" width="120" height="100" fill={p.wall} />
      <rect x="30" y="-40" width="30" height="100" fill={p.wallSide} />
      <path d="M-70 -38 A70 70 0 0 1 70 -38 Z" fill={p.domeBlue} />
      <path d="M0 -108 A70 70 0 0 1 70 -38 L40 -38 A60 70 0 0 0 0 -108Z" fill={p.domeBlueDeep} />
      <circle cx="0" cy="-70" r="12" fill={p.window} />
      <rect x="-40" y="5" width="28" height="55" rx="14" fill={p.doorRed} />
      <rect x="5" y="-10" width="34" height="34" rx="3" fill={p.window} />
    </g>
  );
}

function Tree({ x, y, s, p }: { x: number; y: number; s: number; p: ScenePalette }) {
  return (
    <g transform={`translate(${x} ${y}) scale(${s})`}>
      <rect x="-4" y="0" width="8" height="40" fill={p.trunk} />
      <circle cx="0" cy="-14" r="34" fill={p.tree} />
      <path d="M0 -48 A34 34 0 0 1 0 20 A26 34 0 0 0 0 -48Z" fill={p.treeDeep} />
    </g>
  );
}

function Pine({ x, y, s, fill }: { x: number; y: number; s: number; fill: string }) {
  return <path transform={`translate(${x} ${y}) scale(${s})`} d="M0 -70 L22 0 L-22 0 Z" fill={fill} />;
}

function Lamp({ x, y, p }: { x: number; y: number; p: ScenePalette }) {
  return (
    <g>
      <rect x={x - 2} y={y} width="4" height="90" fill={p.trunk} />
      <circle cx={x} cy={y} r="8" fill={p.lamp} />
    </g>
  );
}

const FLOWERS: readonly [number, number][] = [
  [90, 760],
  [130, 790],
  [180, 770],
  [240, 805],
  [300, 780],
  [340, 820],
  [420, 800],
  [820, 770],
  [870, 800],
  [930, 780],
  [990, 815],
  [1050, 790],
  [1110, 770],
  [1160, 805],
];

/**
 * The whole village: sky, eclipse, hills, three cottages, a winding path and a meadow. Morning is sunlit; Evening is
 * twilight with stars, a golden crescent and lit windows. Decorative; it says nothing a screen reader needs.
 */
export function VillageScene({ mode, className, fit = "slice" }: SceneProps) {
  const p = scenePalette(mode);
  const id = useId().replace(/:/g, "");
  const evening = mode === "evening";
  return (
    <svg
      viewBox="0 0 1200 900"
      preserveAspectRatio={fit === "slice" ? "xMidYMax slice" : "xMidYMid meet"}
      aria-hidden="true"
      data-scene={mode}
      className={cn("block h-full w-full", className)}
    >
      <Sky p={p} id={id} />
      {evening ? STARS.map(([x, y, r]) => <circle key={`${x}-${y}`} cx={x} cy={y} r={r} fill={p.star} />) : null}
      <Orb p={p} id={id} x={740} y={250} r={88} />
      {evening ? null : (
        <>
          <Cloud x={360} y={190} s={1.15} fill={p.cloud} />
          <Cloud x={600} y={110} s={0.75} fill={p.cloud} />
          <Cloud x={470} y={440} s={0.6} fill={p.cloud} />
          <Cloud x={900} y={530} s={0.9} fill={p.cloud} />
        </>
      )}
      <path d="M0 600 Q300 470 620 560 T1200 520 V900 H0Z" fill={p.hillFar} />
      <Pine x={420} y={630} s={1.2} fill={p.pine} />
      <Pine x={460} y={640} s={1.5} fill={p.pine} />
      <Pine x={500} y={640} s={1.0} fill={p.pine} />
      <Pine x={960} y={600} s={1.5} fill={p.pine} />
      <Pine x={1000} y={620} s={1.1} fill={p.pine} />
      <path d="M0 700 Q250 620 560 680 T1200 640 V900 H0Z" fill={p.hillMid} />
      <DomeHouse x={330} y={740} s={1.05} p={p} />
      <House
        x={690}
        y={700}
        s={1.15}
        wall={p.wall}
        side={p.wallSide}
        roof={p.roofCoral}
        door={p.doorTeal}
        window={p.window}
        chimney={{ fill: p.roofCoral, smoke: evening ? p.cloud : p.cloud }}
      />
      <House x={890} y={740} s={0.95} wall={p.wall} side={p.wallSide} roof={p.roofGold} door={p.doorGreen} window={p.window} />
      <Tree x={250} y={760} s={1.1} p={p} />
      <Tree x={540} y={740} s={1.2} p={p} />
      <Tree x={1010} y={700} s={1.1} p={p} />
      <Lamp x={440} y={700} p={p} />
      <Lamp x={810} y={700} p={p} />
      <path d="M650 760 C590 820 870 860 890 900 L970 900 C950 830 730 820 730 760Z" fill={p.path} />
      <path d="M0 780 Q400 740 800 790 T1200 780 V900 H0Z" fill={p.hillNear} />
      <path d="M0 860 Q600 820 1200 860 V900 H0Z" fill={p.meadow} />
      {FLOWERS.map(([x, y]) => (
        <circle key={`${x}-${y}`} cx={x} cy={y} r="4" fill={p.flowers} opacity={evening ? 0.55 : 0.9} />
      ))}
    </svg>
  );
}

/**
 * One cottage close up, a window left open for a small teammate (Where should OpenSecond live? · this computer). A wide,
 * short box crops it on the `middle` (the Look tiles) so its roof stays in view.
 */
export function CottageVignette({ mode, className, crop = "ground" }: { mode: SceneMode; className?: string; crop?: "ground" | "middle" }) {
  const p = scenePalette(mode);
  const id = useId().replace(/:/g, "");
  return (
    <svg
      viewBox="0 0 600 360"
      preserveAspectRatio={crop === "middle" ? "xMidYMid slice" : "xMidYMax slice"}
      aria-hidden="true"
      className={cn("block h-full w-full", className)}
    >
      <defs>
        <linearGradient id={`${id}-sky`} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor={p.skyTop} />
          <stop offset="1" stopColor={p.skyBottom} />
        </linearGradient>
        <radialGradient id={`${id}-haze`}>
          <stop offset="0" stopColor={p.orbHaze} stopOpacity="0.7" />
          <stop offset="1" stopColor={p.orbHaze} stopOpacity="0" />
        </radialGradient>
      </defs>
      <rect width="600" height="360" fill={`url(#${id}-sky)`} />
      <Orb p={p} id={id} x={490} y={90} r={42} />
      {mode === "morning" ? <Cloud x={80} y={70} s={0.8} fill={p.cloud} /> : null}
      <path d="M0 220 Q150 170 320 210 T600 160 V360 H0Z" fill={p.hillFar} />
      <path d="M0 260 Q200 230 400 255 T600 240 V360 H0Z" fill={p.hillMid} />
      <Tree x={70} y={250} s={1.1} p={p} />
      <Tree x={130} y={262} s={0.75} p={p} />
      <Tree x={530} y={250} s={0.95} p={p} />
      <House
        x={300}
        y={250}
        s={1.25}
        wall={p.wall}
        side={p.wallSide}
        roof={p.roofCoral}
        door={p.doorTeal}
        window={p.window}
        chimney={{ fill: p.roofCoral, smoke: p.cloud }}
      />
      <path d="M0 300 Q300 285 600 300 V360 H0Z" fill={p.hillNear} />
    </svg>
  );
}

/** A cottage on soft clouds (Where should OpenSecond live? · OpenSecond Cloud). */
export function CloudVignette({ mode, className }: { mode: SceneMode; className?: string }) {
  const p = scenePalette(mode);
  const id = useId().replace(/:/g, "");
  return (
    <svg viewBox="0 0 600 360" preserveAspectRatio="xMidYMax slice" aria-hidden="true" className={cn("block h-full w-full", className)}>
      <defs>
        <linearGradient id={`${id}-sky`} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor={p.skyTop} />
          <stop offset="1" stopColor={p.skyBottom} />
        </linearGradient>
        <radialGradient id={`${id}-haze`}>
          <stop offset="0" stopColor={p.orbHaze} stopOpacity="0.7" />
          <stop offset="1" stopColor={p.orbHaze} stopOpacity="0" />
        </radialGradient>
      </defs>
      <rect width="600" height="360" fill={`url(#${id}-sky)`} />
      <Orb p={p} id={id} x={480} y={95} r={42} />
      <Cloud x={90} y={90} s={0.9} fill={p.cloud} />
      <Cloud x={230} y={50} s={0.5} fill={p.cloud} />
      <DomeHouse x={300} y={230} s={1.2} p={p} />
      <g fill={p.cloud}>
        <circle cx="60" cy="330" r="80" />
        <circle cx="190" cy="300" r="90" />
        <circle cx="320" cy="290" r="95" />
        <circle cx="450" cy="300" r="90" />
        <circle cx="570" cy="330" r="80" />
        <rect x="0" y="320" width="600" height="40" />
      </g>
    </svg>
  );
}

/** Morning while the app is light, Evening while it is dark. */
export function useSceneMode(): SceneMode {
  const { scheme } = useTheme();
  return scheme === "dark" ? "evening" : "morning";
}
