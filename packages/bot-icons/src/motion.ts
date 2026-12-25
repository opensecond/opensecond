import type { BotCastRole } from "./cast";
import type { BotHairstyleCode } from "./styles";

/** Curved happy eyes drawn as the character pops back out of the typing dots (`xbipEt3s62`). */
export const BOT_HAPPY_EYES_PATH = "M-17 1 Q-11.5 -8 -6 1 M6 1 Q11.5 -8 17 1";

/** Left space bun path for Sam (`B3`), separated so `S1`–`S4` animate each bun independently. */
export const SPACE_BUN_LEFT_PATH = "M-34 -30a11 11 0 1 0 22 0a11 11 0 1 0 -22 0Z";

/** Right space bun path for Sam (`B3`), separated so `S1`–`S4` animate each bun independently. */
export const SPACE_BUN_RIGHT_PATH = "M12 -30a11 11 0 1 0 22 0a11 11 0 1 0 -22 0Z";

/**
 * Expanded headroom viewBox matching the `-52 -61 104 104` origin and scale for native SVG surfaces
 * (`react-native-svg`) that clip strictly to their viewBox bounds.
 */
export const BOT_MOTION_VIEW_BOX = "-76 -104 152 152";

/** Floor clip rect used by Elena `E3` (Peeks) so the character hides cleanly behind `y = 35`. */
export const BOT_FLOOR_CLIP_RECT = { x: -300, y: -400, width: 600, height: 435 } as const;

/** Radius of each plain typing dot in the J swap (`35 * 0.36`). */
export const BOT_DOT_RADIUS = 12.6;

/** Upper clamp for one animation frame delta in seconds. */
export const MAX_FRAME_DT = 0.05;

/** Maximum spring integration substep in seconds for numerical stability. */
export const MAX_SUBSTEP_DT = 0.006;

/** Seconds a thinking move plays before smoothly J-swapping into typing dots. */
export const THINKING_MOVE_DURATION_S = 1.2;

/** Seconds J-swap typing dots stay on screen during a long thinking wait before the next move. */
export const THINKING_DOTS_DURATION_S = 2.4;

/** Single tunable thinking/typing cadence shared by Mobile and Desktop. */
export const THINKING_CADENCE = {
  moveDurationS: THINKING_MOVE_DURATION_S,
  dotsDurationS: THINKING_DOTS_DURATION_S,
} as const;

export interface ThinkingCadence {
  readonly moveDurationS: number;
  readonly dotsDurationS: number;
}

/** Active visual segment inside the rig (`"move"` = thinking move, `"dots"` = J-swap typing dots, `"done"` = happy settle). */
export type ThinkingVisualPhase = "move" | "dots" | "done";

/** Options controlling how `advanceThinkingRig` rotates moves and alternates with typing dots. */
export interface AdvanceThinkingRigOptions {
  readonly rotateMoves?: boolean;
  readonly alternateTyping?: boolean;
  readonly cadence?: Partial<ThinkingCadence>;
}

/** Minimum dwell in seconds before rotating from a calm move at a clean cycle boundary (when `alternateTyping` is false). */
export const MIN_CALM_DWELL_S = 5.0;

/** Relative selection weight for rare energetic moves (`T2`, `G2`) compared with calm moves (`1.0`). */
export const RARE_MOVE_WEIGHT = 0.2;

/**
 * The 18 approved W12.6 thinking move codes.
 * `M2` (Juggles) and `E2` (Follows a spark) are omitted: no orbiting circles.
 */
export type ThinkingMoveCode =
  "M1" | "M3" | "M4" | "T1" | "T2" | "T3" | "T4" | "E1" | "E3" | "E4" | "S1" | "S2" | "S3" | "S4" | "G1" | "G2" | "G3" | "G4";

/** High-level character motion state: thinking moves, J-swap plain dots, or happy reply settle. */
export type ThinkingPhase = "thinking" | "typing" | "done";

/** Affine 2D transform matrix in SVG / `react-native-svg` order: `[a, b, c, d, tx, ty]`. */
export type Matrix2D = readonly [number, number, number, number, number, number];

/** Partial spring goals produced by a single move pose function at cycle time `t` (seconds). */
export interface ThinkingMovePose {
  readonly x?: number;
  readonly y?: number;
  readonly rot?: number;
  readonly tilt?: number;
  readonly s?: number;
  readonly q?: number;
  readonly yaw?: number;
  readonly pit?: number;
  readonly l?: number;
  readonly r?: number;
  readonly el?: number;
  readonly er?: number;
  readonly hr?: number;
  readonly hy?: number;
  readonly hx?: number;
  readonly b1x?: number;
  readonly b1y?: number;
  readonly b2x?: number;
  readonly b2y?: number;
  readonly spin?: number;
  readonly t?: number;
  readonly hp?: number;
}

/** Definition of one character thinking move. */
export interface ThinkingMoveSpec {
  readonly code: ThinkingMoveCode;
  readonly role: BotCastRole;
  readonly name: string;
  readonly period: number;
  readonly calm: boolean;
  readonly weight: number;
  readonly pose: (t: number) => ThinkingMovePose;
}

export interface SpringChannel {
  x: number;
  v: number;
  g: number;
}

const DEF = {
  x: 0,
  y: 0,
  rot: 0,
  tilt: 0,
  s: 1,
  q: 0,
  yaw: 0,
  pit: 0,
  l: 1,
  r: 1,
  el: 1,
  er: 1,
  hr: 0,
  hy: 1,
  hx: 1,
  b1x: 0,
  b1y: 0,
  b2x: 0,
  b2y: 0,
  spin: 0,
  t: 0,
  hp: 0,
} as const;

type ChannelKey = keyof typeof DEF;

const CHANNEL_KEYS = Object.keys(DEF) as ChannelKey[];

/** Mutable spring rig stepped per animation frame outside React state. */
export interface ThinkingRigState {
  readonly role: BotCastRole;
  move: ThinkingMoveSpec;
  phase: ThinkingPhase;
  thinkingSubphase: "move" | "dots";
  subphaseElapsed: number;
  clk: number;
  moveElapsed: number;
  phaseElapsed: number;
  /** Continuous hop clock so trailing dots fade out smoothly instead of dropping on phase exit. */
  hopClock: number;
  /** Continuous leaf spin angle so `G2` leaves never snap when interrupted or rotated. */
  spinAngle: number;
  /** Hysteresis latch keeping Elena `E3` clipped behind the floor edge until she finishes rising. */
  clipFloor: boolean;
  blinkTimer: number;
  rotationsCompleted: number;
  readonly random: () => number;
  readonly ch: Record<ChannelKey, SpringChannel>;
}

export interface ThinkingEyeFrame {
  readonly tx: number;
  readonly ty: number;
  readonly sx: number;
  readonly sy: number;
  readonly opacity: number;
}

export interface ThinkingDotFrame {
  readonly cx: number;
  readonly cy: number;
  readonly r: number;
  readonly visible: boolean;
}

/** Sampled render frame shared by Desktop DOM refs and Mobile `setNativeProps` matrices. */
export interface ThinkingFrame {
  readonly phase: ThinkingPhase;
  readonly visualPhase: ThinkingVisualPhase;
  readonly move: ThinkingMoveCode;
  readonly clipFloor: boolean;
  readonly bx: number;
  readonly by: number;
  readonly scale: number;
  readonly tilt: number;
  readonly rot: number;
  readonly squashX: number;
  readonly squashY: number;
  readonly hairShiftX: number;
  readonly hairRot: number;
  readonly hairScaleX: number;
  readonly hairScaleY: number;
  readonly hairOpacity: number;
  readonly bun1X: number;
  readonly bun1Y: number;
  readonly bun2X: number;
  readonly bun2Y: number;
  readonly leftEye: ThinkingEyeFrame;
  readonly rightEye: ThinkingEyeFrame;
  readonly happyOpacity: number;
  readonly happyTx: number;
  readonly happyTy: number;
  readonly dot2: ThinkingDotFrame;
  readonly dot3: ThinkingDotFrame;
  readonly dotSwap: number;
}

export interface CreateThinkingRigOptions {
  readonly phase?: ThinkingPhase;
  readonly initialMove?: ThinkingMoveCode;
  readonly seed?: number;
  readonly random?: () => number;
  readonly clockOffset?: number;
}

const PI = Math.PI;
const { sin, cos, abs, max, min, pow, exp, floor } = Math;

const clamp = (v: number, a = 0, b = 1): number => min(b, max(a, v));
const mix = (a: number, b: number, t: number): number => a + (b - a) * t;
const ease = (t: number, a: number, b: number): number => {
  const u = clamp((t - a) / (b - a));
  return u * u * u * (u * (6 * u - 15) + 10);
};
const pulse = (t: number, a: number, b: number, c: number, d: number): number => ease(t, a, b) - ease(t, c, d);

/** Prevents zero-scale singular matrices that trigger CoreGraphics warnings on iOS. */
export function nonSingularScale(v: number, eps = 0.002): number {
  if (abs(v) < eps) return v < 0 ? -eps : eps;
  return v;
}

/** Deterministic Mulberry32 PRNG for staggered multi-bot slots and tests. */
export function createSeededRandom(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/**
 * The 18 approved character thinking moves from Doop frame `xbipEt3s62`.
 * `M2` (Juggles) and `E2` (Follows a spark) are intentionally excluded.
 */
export const THINKING_MOVES: readonly ThinkingMoveSpec[] = [
  {
    code: "M1",
    role: "lead",
    name: "Idea pops",
    period: 3.2,
    calm: true,
    weight: 1,
    pose: (t) => {
      const a = pulse(t, 0.15, 0.75, 0.9, 1.08);
      const b = pulse(t, 0.95, 1.2, 1.3, 1.75);
      const c = pulse(t, 0.98, 1.25, 2.2, 2.95);
      return { q: 0.16 * a, y: -20 * b, hy: 1 - 0.5 * a + 0.75 * c, pit: 6 * a - 9 * c, el: 1 + 0.14 * c, er: 1 + 0.14 * c };
    },
  },
  {
    code: "M3",
    role: "lead",
    name: "Bounces on it",
    period: 0.86,
    calm: true,
    weight: 1,
    pose: (t) => {
      const h = sin((PI * t) / 0.86);
      return { y: -26 * h, q: 0.17 * pow(1 - h, 3), pit: -5 * h };
    },
  },
  {
    code: "M4",
    role: "lead",
    name: "Mulls it over",
    period: 3.4,
    calm: true,
    weight: 1,
    pose: (t) => {
      const w = (2 * PI * t) / 3.4;
      return { yaw: 0.42 * sin(w), pit: -3 - 7 * cos(w), tilt: 8 * sin(w), q: 0.02 * cos(2 * w) };
    },
  },
  {
    code: "T1",
    role: "coder",
    name: "Rocks on it",
    period: 2.6,
    calm: true,
    weight: 1,
    pose: (t) => {
      const x = 27 * sin((2 * PI * t) / 2.6);
      return { x, rot: ((x / 35) * 180) / PI, pit: -3 };
    },
  },
  {
    code: "T2",
    role: "coder",
    name: "Somersault",
    period: 2.8,
    calm: false,
    weight: RARE_MOVE_WEIGHT,
    pose: (t) => {
      const a = pulse(t, 0.2, 0.6, 0.72, 0.86);
      const f = ease(t, 0.75, 1.55);
      const h = sin(PI * clamp((t - 0.75) / 0.8));
      const l = pulse(t, 1.5, 1.62, 1.7, 2.1);
      return { q: 0.17 * a + 0.15 * l, y: -42 * h, rot: 360 * f, pit: 4 * a };
    },
  },
  {
    code: "T3",
    role: "coder",
    name: "Reads the code",
    period: 3.3,
    calm: true,
    weight: 1,
    pose: (t) => {
      const n = min(2, floor(t / 0.95));
      const u = t - n * 0.95;
      const on = pulse(t, 0, 0.25, 2.8, 3.2);
      return { s: 1 + 0.1 * on, l: 1 - 0.4 * on, r: 1 - 0.4 * on, yaw: on * mix(-0.42, 0.42, ease(u, 0.1, 0.75)), pit: on * (n * 4 - 2) };
    },
  },
  {
    code: "T4",
    role: "coder",
    name: "Hair puff",
    period: 3.2,
    calm: true,
    weight: 1,
    pose: (t) => {
      const a = pulse(t, 0.2, 0.7, 0.8, 1);
      const b = pulse(t, 0.8, 0.95, 1.05, 1.5);
      const c = pulse(t, 1.35, 1.7, 1.8, 1.95);
      const d = pulse(t, 1.8, 1.95, 2.1, 2.7);
      return {
        s: 1 + 0.07 * (a + c),
        q: 0.05 * (b + d) - 0.03 * (a + c),
        hr: -30 * b - 36 * d,
        hy: 1 + 0.35 * (b + d),
        pit: -8 * pulse(t, 0.1, 0.5, 2.3, 2.9),
        l: 1 - 0.35 * (b + d),
        r: 1 - 0.35 * (b + d),
      };
    },
  },
  {
    code: "E1",
    role: "scout",
    name: "Floats",
    period: 4.0,
    calm: true,
    weight: 1,
    pose: (t) => {
      const w = (2 * PI * t) / 4;
      return { x: 17 * sin(w), y: -13 - 7 * sin(2 * w), rot: 7 * cos(w), yaw: 0.24 * cos(w), pit: -3, hr: -9 * cos(w) };
    },
  },
  {
    code: "E3",
    role: "scout",
    name: "Peeks",
    period: 4.0,
    calm: true,
    weight: 1,
    pose: (t) => {
      const down = pulse(t, 0.2, 0.6, 2.7, 2.95);
      const hid = pulse(t, 0.3, 0.65, 0.95, 1.3);
      const p = pulse(t, 2.75, 2.95, 3.05, 3.4);
      return {
        y: 32 * down + 46 * hid - 12 * p,
        yaw: 0.45 * (-pulse(t, 1.35, 1.6, 1.9, 2.15) + pulse(t, 1.95, 2.2, 2.5, 2.75)),
        pit: -6 * pulse(t, 1, 1.3, 2.6, 2.8),
        hy: 1 + 0.3 * p,
      };
    },
  },
  {
    code: "E4",
    role: "scout",
    name: "Zooms in",
    period: 3.6,
    calm: true,
    weight: 1,
    pose: (t) => {
      const a = pulse(t, 0.2, 0.6, 1.4, 1.8);
      const b = pulse(t, 1.75, 2.15, 2.9, 3.3);
      return {
        er: 1 + 0.42 * a - 0.2 * b,
        el: 1 + 0.42 * b - 0.2 * a,
        r: 1 - 0.25 * b,
        l: 1 - 0.25 * a,
        tilt: 7 * a - 7 * b,
        yaw: 0.2 * a - 0.2 * b,
        s: 1 + 0.05 * (a + b),
        pit: 2 * (a + b),
      };
    },
  },
  {
    code: "S1",
    role: "everyday",
    name: "Buns take turns",
    period: 1.3,
    calm: true,
    weight: 1,
    pose: (t) => {
      const w = (2 * PI * t) / 1.3;
      const a = max(0, sin(w));
      const b = max(0, -sin(w));
      return { b1y: -9.5 * a * a, b2y: -9.5 * b * b, tilt: 3.5 * sin(w), pit: -5, yaw: -0.14 * sin(w) };
    },
  },
  {
    code: "S2",
    role: "everyday",
    name: "Buns swap",
    period: 2.0,
    calm: true,
    weight: 1,
    pose: (t) => {
      const u = ease(t, 0.35, 1.15);
      const h = sin(PI * u);
      return {
        b1x: 46 * u,
        b2x: -46 * u,
        b1y: -34 * h,
        b2y: -13 * h,
        q: 0.09 * pulse(t, 0.1, 0.3, 0.35, 0.5) + 0.06 * pulse(t, 1.05, 1.2, 1.25, 1.6),
        pit: -8 * pulse(t, 0.3, 0.5, 1.1, 1.5),
        yaw: 0.3 * sin(2 * PI * u),
      };
    },
  },
  {
    code: "S3",
    role: "everyday",
    name: "Jelly",
    period: 2.8,
    calm: true,
    weight: 1,
    pose: (t) => {
      const k = ease(t, 0, 0.12) * exp(-1.05 * t) * (1 - ease(t, 2.3, 2.8));
      const w = sin((2 * PI * t) / 0.7);
      return { q: 0.34 * k * w, tilt: 15 * k * sin((2 * PI * t) / 0.93), b1y: 6 * k * w, b2y: -6 * k * w, pit: -3 * k };
    },
  },
  {
    code: "S4",
    role: "everyday",
    name: "Listens",
    period: 4.0,
    calm: true,
    weight: 1,
    pose: (t) => {
      const a = pulse(t, 0.2, 0.65, 1.6, 2.05);
      const b = pulse(t, 2.05, 2.5, 3.4, 3.85);
      return { tilt: -13 * a + 13 * b, b2y: -8.5 * a, b1y: -8.5 * b, yaw: 0.34 * a - 0.34 * b, pit: -6 * (a + b) };
    },
  },
  {
    code: "G1",
    role: "guard",
    name: "Grows an idea",
    period: 3.6,
    calm: true,
    weight: 1,
    pose: (t) => {
      const a = pulse(t, 0.1, 0.6, 0.75, 1.3);
      const b = pulse(t, 0.8, 1.4, 2.7, 3.4);
      return { hy: 1 - 0.75 * a + 0.7 * b, hx: 1 - 0.4 * a + 0.12 * b, hr: 13 * b * sin((t - 1) * 4.4), pit: 4 * a - 8 * b, q: 0.07 * a };
    },
  },
  {
    code: "G2",
    role: "guard",
    name: "Lifts off",
    period: 3.8,
    calm: false,
    weight: RARE_MOVE_WEIGHT,
    pose: (t) => {
      const h = pulse(t, 0.6, 1.35, 2.5, 3.1);
      const sp = pulse(t, 0.1, 0.6, 2.9, 3.4);
      const l = pulse(t, 3, 3.14, 3.2, 3.6);
      return {
        y: -32 * h - 3 * h * sin(t * 7),
        spin: sp,
        q: 0.07 * pulse(t, 0.1, 0.45, 0.6, 0.8) + 0.13 * l,
        tilt: 4 * h * sin(t * 3.2),
        pit: 6 * h,
      };
    },
  },
  {
    code: "G3",
    role: "guard",
    name: "One eye open",
    period: 4.6,
    calm: true,
    weight: 1,
    pose: (t) => {
      const z = pulse(t, 0.1, 0.5, 4, 4.4);
      const a = pulse(t, 1, 1.25, 2.05, 2.3);
      const b = pulse(t, 2.4, 2.65, 3.5, 3.75);
      return {
        l: 1 - 0.93 * z * (1 - b),
        r: 1 - 0.93 * z * (1 - a),
        yaw: 0.3 * a - 0.3 * b,
        s: 1 + 0.018 * sin(t * 2.7),
        hr: 4 * sin(t * 1.366),
      };
    },
  },
  {
    code: "G4",
    role: "guard",
    name: "Deep breath",
    period: 4.2,
    calm: true,
    weight: 1,
    pose: (t) => {
      const a = pulse(t, 0.2, 1.7, 2, 3.7);
      return {
        s: 1 + 0.15 * a,
        q: -0.03 * a,
        l: 1 - 0.85 * pulse(t, 0.5, 1.2, 3, 3.6),
        r: 1 - 0.85 * pulse(t, 0.5, 1.2, 3, 3.6),
        hr: pulse(t, 2, 2.2, 3.2, 3.7) * 9 * sin(t * 12),
        hy: 1 + 0.18 * a,
      };
    },
  },
];

export const THINKING_MOVE_BY_CODE: Readonly<Record<ThinkingMoveCode, ThinkingMoveSpec>> = Object.fromEntries(
  THINKING_MOVES.map((m) => [m.code, m]),
) as Record<ThinkingMoveCode, ThinkingMoveSpec>;

export const THINKING_MOVES_BY_ROLE: Readonly<Record<BotCastRole, readonly ThinkingMoveSpec[]>> = {
  lead: THINKING_MOVES.filter((m) => m.role === "lead"),
  coder: THINKING_MOVES.filter((m) => m.role === "coder"),
  scout: THINKING_MOVES.filter((m) => m.role === "scout"),
  everyday: THINKING_MOVES.filter((m) => m.role === "everyday"),
  guard: THINKING_MOVES.filter((m) => m.role === "guard"),
};

/** Returns the approved moves belonging to `role`. */
export function getThinkingMovesForRole(role: BotCastRole): readonly ThinkingMoveSpec[] {
  return THINKING_MOVES_BY_ROLE[role];
}

/** True when a hairstyle uses Sam's twin space buns (`B3`) so buns can animate individually. */
export function isSpaceBunsStyle(style?: BotHairstyleCode | null): boolean {
  return style === "B3";
}

/** Picks an initial calm move for `role` (never starts with rare `T2` or `G2`). */
export function pickInitialThinkingMove(role: BotCastRole, random: () => number = Math.random): ThinkingMoveSpec {
  const calmMoves = THINKING_MOVES_BY_ROLE[role].filter((m) => m.calm);
  const idx = min(calmMoves.length - 1, max(0, floor(random() * calmMoves.length)));
  return calmMoves[idx]!;
}

/** Weighted next-move picker avoiding immediate repeats and restricting rare moves (`T2`/`G2`). */
export function pickNextThinkingMove(
  role: BotCastRole,
  currentCode: ThinkingMoveCode,
  allowRare: boolean,
  random: () => number = Math.random,
): ThinkingMoveSpec {
  const candidates = THINKING_MOVES_BY_ROLE[role].filter((m) => m.code !== currentCode && (allowRare || m.calm));
  const pool = candidates.length > 0 ? candidates : THINKING_MOVES_BY_ROLE[role].filter((m) => m.calm);
  let total = 0;
  for (const m of pool) total += m.weight;
  let draw = clamp(random(), 0, 0.9999999) * total;
  for (const m of pool) {
    draw -= m.weight;
    if (draw <= 0) return m;
  }
  return pool[pool.length - 1]!;
}

function isRigShowingDots(rig: ThinkingRigState): boolean {
  return rig.phase === "typing" || (rig.phase === "thinking" && rig.thinkingSubphase === "dots");
}

function normalizeWrapChannels(rig: ThinkingRigState): void {
  while (rig.ch.rot.x > 180) rig.ch.rot.x -= 360;
  while (rig.ch.rot.x < -180) rig.ch.rot.x += 360;
  if (rig.ch.b1x.x > 23) {
    rig.ch.b1x.x -= 46;
    rig.ch.b2x.x += 46;
  }
}

/** Creates a fresh spring rig initialized to `options.phase` (`"thinking"` by default). */
export function createThinkingRig(role: BotCastRole, options: CreateThinkingRigOptions = {}): ThinkingRigState {
  const random = options.random ?? (options.seed !== undefined ? createSeededRandom(options.seed) : Math.random);
  const phase: ThinkingPhase = options.phase ?? "thinking";
  const requested = options.initialMove ? THINKING_MOVE_BY_CODE[options.initialMove] : undefined;
  const move = requested && requested.role === role ? requested : pickInitialThinkingMove(role, random);

  const ch = {} as Record<ChannelKey, SpringChannel>;
  for (const k of CHANNEL_KEYS) {
    ch[k] = { x: DEF[k], v: 0, g: DEF[k] };
  }
  const clk = options.clockOffset !== undefined ? ((options.clockOffset % move.period) + move.period) % move.period : 0;
  if (phase === "thinking" && clk > 0) {
    const initialPose = move.pose(clk);
    for (const k of CHANNEL_KEYS) {
      const v = initialPose[k];
      if (v !== undefined) {
        ch[k].x = v;
        ch[k].g = v;
      }
    }
  } else if (phase === "typing") {
    ch.t.x = 1;
    ch.t.g = 1;
  } else if (phase === "done") {
    ch.hp.x = 1;
    ch.hp.g = 1;
  }

  return {
    role,
    move,
    phase,
    thinkingSubphase: phase === "typing" ? "dots" : "move",
    subphaseElapsed: 0,
    clk,
    moveElapsed: 0,
    phaseElapsed: 0,
    hopClock: 0,
    spinAngle: 0,
    clipFloor: phase === "thinking" && move.code === "E3" && ch.y.x > 0.5,
    blinkTimer: 1 + random() * 3,
    rotationsCompleted: 0,
    random,
    ch,
  };
}

/** Switches a rig cleanly between `"thinking"`, `"typing"` (J swap), and `"done"` (happy settle). */
export function setThinkingRigPhase(rig: ThinkingRigState, nextPhase: ThinkingPhase): void {
  if (rig.phase === nextPhase) return;
  const prevPhase = rig.phase;
  const wasShowingDots = isRigShowingDots(rig);
  const wasInMove = prevPhase === "thinking" && rig.thinkingSubphase === "move";
  if (wasInMove) {
    normalizeWrapChannels(rig);
  }
  rig.phase = nextPhase;
  rig.phaseElapsed = 0;
  rig.subphaseElapsed = 0;
  if (nextPhase === "typing") {
    rig.thinkingSubphase = "dots";
    if (!wasShowingDots && rig.ch.t.x <= 0.02) {
      rig.hopClock = 0;
    }
  } else if (nextPhase === "thinking") {
    rig.thinkingSubphase = "move";
    rig.clk = 0;
    rig.moveElapsed = 0;
    if (prevPhase === "typing") {
      rig.move = pickNextThinkingMove(rig.role, rig.move.code, false, rig.random);
    }
  }
}

/** Advances the rig springs by `rawDtSec` (clamped and substepped identically to `xbipEt3s62`). */
export function advanceThinkingRig(rig: ThinkingRigState, rawDtSec: number, options?: AdvanceThinkingRigOptions): void {
  const rotateMoves = options?.rotateMoves !== false;
  const alternateTyping = options?.alternateTyping !== false;
  const moveDurationS = options?.cadence?.moveDurationS ?? THINKING_CADENCE.moveDurationS;
  const dotsDurationS = options?.cadence?.dotsDurationS ?? THINKING_CADENCE.dotsDurationS;
  let rem = min(MAX_FRAME_DT, max(0, rawDtSec));
  while (rem > 0) {
    const h = min(rem, MAX_SUBSTEP_DT);
    rig.phaseElapsed += h;
    rig.hopClock += h;
    rig.spinAngle += h * 19;
    rig.blinkTimer -= h;
    if (rig.blinkTimer < -0.2) {
      rig.blinkTimer = 2.2 + rig.random() * 3;
    }

    let p: ThinkingMovePose = {};
    if (rig.phase === "thinking" && rig.thinkingSubphase === "move") {
      if (rig.moveElapsed < 0.02 && rig.ch.rot.x > 180) {
        rig.ch.rot.x -= 360;
      }
      rig.clk += h;
      rig.moveElapsed += h;
      rig.subphaseElapsed += h;
      if (rig.clk >= rig.move.period) {
        rig.clk -= rig.move.period;
        if (rig.move.code === "S2") {
          rig.ch.b1x.x -= 46;
          rig.ch.b2x.x += 46;
        }
        if (rig.move.code === "T2") {
          rig.ch.rot.x -= 360;
        }
        if (!alternateTyping && rotateMoves) {
          const minDwell = rig.move.calm ? MIN_CALM_DWELL_S : rig.move.period;
          if (rig.moveElapsed >= minDwell - 1e-4) {
            normalizeWrapChannels(rig);
            const allowRare = rig.move.calm && rig.rotationsCompleted >= 1;
            rig.move = pickNextThinkingMove(rig.role, rig.move.code, allowRare, rig.random);
            rig.moveElapsed = 0;
            rig.rotationsCompleted += 1;
          }
        }
      }
      if (alternateTyping && moveDurationS > 0 && rig.subphaseElapsed >= moveDurationS - 1e-4) {
        normalizeWrapChannels(rig);
        rig.thinkingSubphase = "dots";
        rig.subphaseElapsed = 0;
        if (rig.ch.t.x <= 0.02) {
          rig.hopClock = 0;
        }
        p = { t: 1 };
      } else {
        p = rig.move.pose(rig.clk);
      }
    } else if (rig.phase === "thinking" && rig.thinkingSubphase === "dots") {
      rig.subphaseElapsed += h;
      if (alternateTyping && dotsDurationS > 0 && rig.subphaseElapsed >= dotsDurationS - 1e-4) {
        normalizeWrapChannels(rig);
        rig.thinkingSubphase = "move";
        rig.subphaseElapsed = 0;
        rig.clk = 0;
        rig.moveElapsed = 0;
        if (rotateMoves) {
          const allowRare = rig.move.calm && rig.rotationsCompleted >= 1;
          rig.move = pickNextThinkingMove(rig.role, rig.move.code, allowRare, rig.random);
          rig.rotationsCompleted += 1;
        }
        p = rig.move.pose(rig.clk);
      } else {
        p = { t: 1 };
        normalizeWrapChannels(rig);
      }
    } else if (rig.phase === "typing") {
      p = { t: 1 };
      normalizeWrapChannels(rig);
    } else {
      p = { hp: 1 };
      normalizeWrapChannels(rig);
    }

    for (const k of CHANNEL_KEYS) {
      const a = rig.ch[k];
      const isSwap = k === "t";
      a.g = p[k] ?? DEF[k];
      a.v += ((isSwap ? 125 : 310) * (a.g - a.x) - (isSwap ? 18.5 : 33) * a.v) * h;
      a.x += a.v * h;
    }

    const inMove = rig.phase === "thinking" && rig.thinkingSubphase === "move";
    rig.clipFloor = (rig.move.code === "E3" && inMove) || (rig.clipFloor && rig.ch.y.x > 0.5);

    rem -= h;
  }
}

/** Smooth hopping wave for the three plain J-swap typing dots. */
export function dotHop(t: number, index: 0 | 1 | 2): number {
  const v = sin((t * 1.15 - index * 0.15) * 2 * PI);
  return t > 0.32 && v > 0 ? v * v * clamp((t - 0.32) * 4) : 0;
}

/** Samples the current render frame from `rig` (`keep = 0`, plain dots only). */
export function sampleThinkingFrame(rig: ThinkingRigState): ThinkingFrame {
  const t = rig.ch.t.x;
  const t1 = clamp(t);
  const h = clamp(rig.ch.hp.x);
  const b0 = dotHop(rig.hopClock, 0) * t1;
  const b1 = dotHop(rig.hopClock, 1) * t1;
  const b2 = dotHop(rig.hopClock, 2) * t1;

  const yaw = rig.ch.yaw.x;
  const q = rig.ch.q.x;
  const s = rig.ch.s.x;

  const scale = nonSingularScale((1 - 0.64 * t) * s);
  const bx = rig.ch.x.x - 32 * t;
  const by = rig.ch.y.x + 35 * (1 - s) * (1 - t1) + 20 * t - b0 * 15;
  const bp = rig.blinkTimer < 0 ? sin(clamp(-rig.blinkTimer / 0.2) * PI) : 0;

  const hk = clamp(1 - t * 1.15, 0, 1.1);
  const hairScaleY = nonSingularScale(max(0.05, rig.ch.hy.x + clamp(rig.ch.y.v * 0.0016, -0.2, 0.3)) * hk);
  const hairRot = rig.ch.hr.x + clamp(-rig.ch.yaw.v * 2 - rig.ch.x.v * 0.07, -16, 16);
  const hairScaleX = nonSingularScale(rig.ch.hx.x * (0.5 + 0.5 * hk) * mix(1, cos(rig.spinAngle), clamp(rig.ch.spin.x)));
  const hairOpacity = clamp(hk * 4, 0, 1);

  const eyeOpacity = clamp(1 - t * 1.7) * clamp((1 - h) * 4, 0, 1);
  const sampleEye = (right: boolean): ThinkingEyeFrame => {
    const a = yaw + (right ? 0.335 : -0.335);
    const c = max(0, cos(a));
    const z = right ? rig.ch.er.x : rig.ch.el.x;
    const lidRaw = right ? rig.ch.r.x : rig.ch.l.x;
    const lid = clamp(lidRaw * (1 - 0.93 * bp), 0.07, 1.3) * (1 - h);
    return {
      tx: 35 * sin(a),
      ty: -2 + rig.ch.pit.x,
      sx: nonSingularScale((c / 0.944) * z),
      sy: nonSingularScale(lid * z),
      opacity: eyeOpacity,
    };
  };

  const dotsVisible = t1 > 0.02;
  const dotRadius = dotsVisible ? max(0, BOT_DOT_RADIUS * t1) : 0;
  const inMove = rig.phase === "thinking" && rig.thinkingSubphase === "move";
  const visualPhase: ThinkingVisualPhase = rig.phase === "done" ? "done" : isRigShowingDots(rig) ? "dots" : "move";

  return {
    phase: rig.phase,
    visualPhase,
    move: rig.move.code,
    clipFloor: rig.clipFloor || (rig.move.code === "E3" && inMove),
    bx,
    by,
    scale,
    tilt: rig.ch.tilt.x * (1 - t1),
    rot: rig.ch.rot.x,
    squashX: nonSingularScale(1 + q),
    squashY: nonSingularScale(1 - q),
    hairShiftX: sin(yaw) * 4,
    hairRot,
    hairScaleX,
    hairScaleY,
    hairOpacity,
    bun1X: rig.ch.b1x.x,
    bun1Y: rig.ch.b1y.x,
    bun2X: rig.ch.b2x.x,
    bun2Y: rig.ch.b2y.x,
    leftEye: sampleEye(false),
    rightEye: sampleEye(true),
    happyOpacity: h * clamp(1 - t * 1.7),
    happyTx: 33 * sin(yaw),
    happyTy: rig.ch.pit.x,
    dot2: {
      visible: dotsVisible,
      cx: dotsVisible ? bx + 34 * t : 0,
      cy: dotsVisible ? 20 * t - b1 * 15 : 0,
      r: dotRadius,
    },
    dot3: {
      visible: dotsVisible,
      cx: dotsVisible ? bx + 68 * t : 0,
      cy: dotsVisible ? 20 * t - b2 * 15 : 0,
      r: dotRadius,
    },
    dotSwap: t,
  };
}

/** Static frame used when Reduce Motion is active or for calm badge icons (`ThinkingSheet`). */
export function staticThinkingFrame(role: BotCastRole, phase: ThinkingPhase): ThinkingFrame {
  const move = THINKING_MOVES_BY_ROLE[role][0]!.code;
  const restLeft: ThinkingEyeFrame = { tx: 35 * sin(-0.335), ty: -2, sx: 1, sy: 1, opacity: phase === "thinking" ? 1 : 0 };
  const restRight: ThinkingEyeFrame = { tx: 35 * sin(0.335), ty: -2, sx: 1, sy: 1, opacity: phase === "thinking" ? 1 : 0 };

  if (phase === "typing") {
    return {
      phase,
      visualPhase: "dots",
      move,
      clipFloor: false,
      bx: -32,
      by: 20,
      scale: 0.36,
      tilt: 0,
      rot: 0,
      squashX: 1,
      squashY: 1,
      hairShiftX: 0,
      hairRot: 0,
      hairScaleX: 0.5,
      hairScaleY: 0.002,
      hairOpacity: 0,
      bun1X: 0,
      bun1Y: 0,
      bun2X: 0,
      bun2Y: 0,
      leftEye: restLeft,
      rightEye: restRight,
      happyOpacity: 0,
      happyTx: 0,
      happyTy: 0,
      dot2: { visible: true, cx: 2, cy: 20, r: BOT_DOT_RADIUS },
      dot3: { visible: true, cx: 36, cy: 20, r: BOT_DOT_RADIUS },
      dotSwap: 1,
    };
  }

  return {
    phase,
    visualPhase: phase === "done" ? "done" : "move",
    move,
    clipFloor: false,
    bx: 0,
    by: 0,
    scale: 1,
    tilt: 0,
    rot: 0,
    squashX: 1,
    squashY: 1,
    hairShiftX: 0,
    hairRot: 0,
    hairScaleX: 1,
    hairScaleY: 1,
    hairOpacity: 1,
    bun1X: 0,
    bun1Y: 0,
    bun2X: 0,
    bun2Y: 0,
    leftEye: restLeft,
    rightEye: restRight,
    happyOpacity: phase === "done" ? 1 : 0,
    happyTx: 0,
    happyTy: 0,
    dot2: { visible: false, cx: 0, cy: 0, r: 0 },
    dot3: { visible: false, cx: 0, cy: 0, r: 0 },
    dotSwap: 0,
  };
}

function mulMat(m1: Matrix2D, m2: Matrix2D): Matrix2D {
  return [
    m1[0] * m2[0] + m1[2] * m2[1],
    m1[1] * m2[0] + m1[3] * m2[1],
    m1[0] * m2[2] + m1[2] * m2[3],
    m1[1] * m2[2] + m1[3] * m2[3],
    m1[0] * m2[4] + m1[2] * m2[5] + m1[4],
    m1[1] * m2[4] + m1[3] * m2[5] + m1[5],
  ];
}

const tMat = (tx: number, ty: number): Matrix2D => [1, 0, 0, 1, tx, ty];
const sMat = (sx: number, sy: number): Matrix2D => [sx, 0, 0, sy, 0, 0];
const rMat = (deg: number): Matrix2D => {
  const rad = (deg * PI) / 180;
  const c = cos(rad);
  const s = sin(rad);
  return [c, s, -s, c, 0, 0];
};

/** Affine transform matrix for the character body + face rig. */
export function rigMatrix(frame: ThinkingFrame): Matrix2D {
  let m = tMat(frame.bx, frame.by);
  m = mulMat(m, sMat(frame.scale, frame.scale));
  m = mulMat(m, tMat(0, 35));
  m = mulMat(m, rMat(frame.tilt));
  m = mulMat(m, tMat(0, -35));
  m = mulMat(m, rMat(frame.rot));
  m = mulMat(m, tMat(0, 35));
  m = mulMat(m, sMat(frame.squashX, frame.squashY));
  m = mulMat(m, tMat(0, -35));
  return m;
}

/** Affine transform matrix for the hairstyle layer anchored at `(0, -29)`. */
export function hairMatrix(frame: ThinkingFrame): Matrix2D {
  let m = tMat(frame.hairShiftX, -29);
  m = mulMat(m, rMat(frame.hairRot));
  m = mulMat(m, sMat(frame.hairScaleX, frame.hairScaleY));
  m = mulMat(m, tMat(0, 29));
  return m;
}

/** Affine transform matrix for one eye group. */
export function eyeMatrix(eye: ThinkingEyeFrame): Matrix2D {
  return mulMat(tMat(eye.tx, eye.ty), sMat(eye.sx, eye.sy));
}

/** Pure translation matrix (used for Sam's space buns). */
export function translateMatrix(tx: number, ty: number): Matrix2D {
  return tMat(tx, ty);
}

/** Non-singular scale + translation matrix for J-swap trailing typing dots. */
export function dotMatrix(dot: ThinkingDotFrame): Matrix2D {
  const s = nonSingularScale(dot.r / BOT_DOT_RADIUS);
  return [s, 0, 0, s, dot.cx, dot.cy];
}

const fmt = (n: number): string => (abs(n) < 1e-4 ? "0" : n.toFixed(3).replace(/\.?0+$/, ""));

/** Formats a `Matrix2D` as an SVG `matrix(...)` transform string. */
export function formatMatrixSvg(m: Matrix2D): string {
  return `matrix(${fmt(m[0])} ${fmt(m[1])} ${fmt(m[2])} ${fmt(m[3])} ${fmt(m[4])} ${fmt(m[5])})`;
}

/** Formats the SVG transform attribute for the character body + face rig. */
export function formatRigTransform(frame: ThinkingFrame): string {
  return `translate(${fmt(frame.bx)} ${fmt(frame.by)}) scale(${fmt(frame.scale)}) rotate(${fmt(frame.tilt)} 0 35) rotate(${fmt(frame.rot)}) translate(0 35) scale(${fmt(frame.squashX)} ${fmt(frame.squashY)}) translate(0 -35)`;
}

/** Formats the SVG transform attribute for the hairstyle layer. */
export function formatHairTransform(frame: ThinkingFrame): string {
  return `translate(${fmt(frame.hairShiftX)} -29) rotate(${fmt(frame.hairRot)}) scale(${fmt(frame.hairScaleX)} ${fmt(frame.hairScaleY)}) translate(0 29)`;
}

/** Formats the SVG transform attribute for one eye group. */
export function formatEyeTransform(eye: ThinkingEyeFrame): string {
  return `translate(${fmt(eye.tx)} ${fmt(eye.ty)}) scale(${fmt(eye.sx)} ${fmt(eye.sy)})`;
}
