import type { BotCastRole } from "@opensecond/bot-icons";
import type { ThinkingFrame, ThinkingMoveCode, ThinkingPhase, ThinkingVisualPhase } from "@opensecond/bot-icons/motion";

export type WorkletMatrix2D = [number, number, number, number, number, number];

export interface WorkletSpringChannel {
  x: number;
  v: number;
  g: number;
}

export type WorkletChannelKey =
  | "x"
  | "y"
  | "rot"
  | "tilt"
  | "s"
  | "q"
  | "yaw"
  | "pit"
  | "l"
  | "r"
  | "el"
  | "er"
  | "hr"
  | "hy"
  | "hx"
  | "b1x"
  | "b1y"
  | "b2x"
  | "b2y"
  | "spin"
  | "t"
  | "hp";

interface WorkletMovePose {
  x?: number;
  y?: number;
  rot?: number;
  tilt?: number;
  s?: number;
  q?: number;
  yaw?: number;
  pit?: number;
  l?: number;
  r?: number;
  el?: number;
  er?: number;
  hr?: number;
  hy?: number;
  hx?: number;
  b1x?: number;
  b1y?: number;
  b2x?: number;
  b2y?: number;
  spin?: number;
  t?: number;
  hp?: number;
}

/** Fully serializable rig state driven inside Reanimated UI-thread worklets. */
export interface WorkletRigState {
  role: BotCastRole;
  moveCode: ThinkingMoveCode;
  phase: ThinkingPhase;
  thinkingSubphase: "move" | "dots";
  subphaseElapsed: number;
  clk: number;
  moveElapsed: number;
  phaseElapsed: number;
  hopClock: number;
  spinAngle: number;
  clipFloor: boolean;
  blinkTimer: number;
  rotationsCompleted: number;
  rngState: number;
  ch: Record<WorkletChannelKey, WorkletSpringChannel>;
}

/** Affine matrices and opacities sampled once per UI frame for animated SVG groups. */
export interface WorkletFrameMatrices {
  clipFloor: boolean;
  visualPhase: ThinkingVisualPhase;
  rigMatrix: WorkletMatrix2D;
  rigOpacity: number;
  hairMatrix: WorkletMatrix2D;
  hairOpacity: number;
  bun1Matrix: WorkletMatrix2D;
  bun2Matrix: WorkletMatrix2D;
  leftEyeMatrix: WorkletMatrix2D;
  leftEyeOpacity: number;
  rightEyeMatrix: WorkletMatrix2D;
  rightEyeOpacity: number;
  happyMatrix: WorkletMatrix2D;
  happyOpacity: number;
  dot2Matrix: WorkletMatrix2D;
  dot2Opacity: number;
  dot3Matrix: WorkletMatrix2D;
  dot3Opacity: number;
}

export interface CreateWorkletRigOptions {
  phase?: ThinkingPhase;
  initialMove?: ThinkingMoveCode;
  seed?: number;
  clockOffset?: number;
}

const CHANNEL_KEYS: WorkletChannelKey[] = [
  "x",
  "y",
  "rot",
  "tilt",
  "s",
  "q",
  "yaw",
  "pit",
  "l",
  "r",
  "el",
  "er",
  "hr",
  "hy",
  "hx",
  "b1x",
  "b1y",
  "b2x",
  "b2y",
  "spin",
  "t",
  "hp",
];

function channelDefault(k: WorkletChannelKey): number {
  "worklet";
  if (k === "s" || k === "l" || k === "r" || k === "el" || k === "er" || k === "hy" || k === "hx") {
    return 1;
  }
  return 0;
}

function clamp(v: number, a = 0, b = 1): number {
  "worklet";
  return Math.min(b, Math.max(a, v));
}

function mix(a: number, b: number, t: number): number {
  "worklet";
  return a + (b - a) * t;
}

function ease(t: number, a: number, b: number): number {
  "worklet";
  const u = clamp((t - a) / (b - a));
  return u * u * u * (u * (6 * u - 15) + 10);
}

function pulse(t: number, a: number, b: number, c: number, d: number): number {
  "worklet";
  return ease(t, a, b) - ease(t, c, d);
}

function nonSingularScale(v: number, eps = 0.002): number {
  "worklet";
  if (Math.abs(v) < eps) return v < 0 ? -eps : eps;
  return v;
}

function nextRandom(rig: WorkletRigState): number {
  "worklet";
  let state = (rig.rngState + 0x6d2b79f5) >>> 0;
  rig.rngState = state;
  let t = Math.imul(state ^ (state >>> 15), 1 | state);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
}

function roleOfMove(code: ThinkingMoveCode): BotCastRole {
  "worklet";
  switch (code) {
    case "M1":
    case "M3":
    case "M4":
      return "lead";
    case "T1":
    case "T2":
    case "T3":
    case "T4":
      return "coder";
    case "E1":
    case "E3":
    case "E4":
      return "scout";
    case "S1":
    case "S2":
    case "S3":
    case "S4":
      return "everyday";
    case "G1":
    case "G2":
    case "G3":
    case "G4":
      return "guard";
  }
}

function movePeriod(code: ThinkingMoveCode): number {
  "worklet";
  switch (code) {
    case "M1":
      return 3.2;
    case "M3":
      return 0.86;
    case "M4":
      return 3.4;
    case "T1":
      return 2.6;
    case "T2":
      return 2.8;
    case "T3":
      return 3.3;
    case "T4":
      return 3.2;
    case "E1":
      return 4.0;
    case "E3":
      return 4.0;
    case "E4":
      return 3.6;
    case "S1":
      return 1.3;
    case "S2":
      return 2.0;
    case "S3":
      return 2.8;
    case "S4":
      return 4.0;
    case "G1":
      return 3.6;
    case "G2":
      return 3.8;
    case "G3":
      return 4.6;
    case "G4":
      return 4.2;
  }
}

function isCalmMove(code: ThinkingMoveCode): boolean {
  "worklet";
  return code !== "T2" && code !== "G2";
}

function moveWeight(code: ThinkingMoveCode): number {
  "worklet";
  return code === "T2" || code === "G2" ? 0.2 : 1;
}

function movesForRole(role: BotCastRole): ThinkingMoveCode[] {
  "worklet";
  switch (role) {
    case "lead":
      return ["M1", "M3", "M4"];
    case "coder":
      return ["T1", "T2", "T3", "T4"];
    case "scout":
      return ["E1", "E3", "E4"];
    case "everyday":
      return ["S1", "S2", "S3", "S4"];
    case "guard":
      return ["G1", "G2", "G3", "G4"];
  }
}

function pickInitialMove(role: BotCastRole, r: number): ThinkingMoveCode {
  "worklet";
  const all = movesForRole(role);
  const calm: ThinkingMoveCode[] = [];
  for (let i = 0; i < all.length; i += 1) {
    const code = all[i]!;
    if (isCalmMove(code)) calm.push(code);
  }
  const idx = Math.min(calm.length - 1, Math.max(0, Math.floor(r * calm.length)));
  return calm[idx]!;
}

function pickNextMove(role: BotCastRole, currentCode: ThinkingMoveCode, allowRare: boolean, r: number): ThinkingMoveCode {
  "worklet";
  const all = movesForRole(role);
  const candidates: ThinkingMoveCode[] = [];
  for (let i = 0; i < all.length; i += 1) {
    const code = all[i]!;
    if (code !== currentCode && (allowRare || isCalmMove(code))) candidates.push(code);
  }
  const pool: ThinkingMoveCode[] = [];
  if (candidates.length > 0) {
    for (let i = 0; i < candidates.length; i += 1) pool.push(candidates[i]!);
  } else {
    for (let i = 0; i < all.length; i += 1) {
      const code = all[i]!;
      if (isCalmMove(code)) pool.push(code);
    }
  }
  let total = 0;
  for (let i = 0; i < pool.length; i += 1) total += moveWeight(pool[i]!);
  let draw = clamp(r, 0, 0.9999999) * total;
  for (let i = 0; i < pool.length; i += 1) {
    const code = pool[i]!;
    draw -= moveWeight(code);
    if (draw <= 0) return code;
  }
  return pool[pool.length - 1]!;
}

function evaluateMovePose(code: ThinkingMoveCode, t: number): WorkletMovePose {
  "worklet";
  const PI = Math.PI;
  const sin = Math.sin;
  const cos = Math.cos;
  switch (code) {
    case "M1": {
      const a = pulse(t, 0.15, 0.75, 0.9, 1.08);
      const b = pulse(t, 0.95, 1.2, 1.3, 1.75);
      const c = pulse(t, 0.98, 1.25, 2.2, 2.95);
      return { q: 0.16 * a, y: -20 * b, hy: 1 - 0.5 * a + 0.75 * c, pit: 6 * a - 9 * c, el: 1 + 0.14 * c, er: 1 + 0.14 * c };
    }
    case "M3": {
      const h = sin((PI * t) / 0.86);
      return { y: -26 * h, q: 0.17 * Math.pow(1 - h, 3), pit: -5 * h };
    }
    case "M4": {
      const w = (2 * PI * t) / 3.4;
      return { yaw: 0.42 * sin(w), pit: -3 - 7 * cos(w), tilt: 8 * sin(w), q: 0.02 * cos(2 * w) };
    }
    case "T1": {
      const x = 27 * sin((2 * PI * t) / 2.6);
      return { x, rot: ((x / 35) * 180) / PI, pit: -3 };
    }
    case "T2": {
      const a = pulse(t, 0.2, 0.6, 0.72, 0.86);
      const f = ease(t, 0.75, 1.55);
      const h = sin(PI * clamp((t - 0.75) / 0.8));
      const l = pulse(t, 1.5, 1.62, 1.7, 2.1);
      return { q: 0.17 * a + 0.15 * l, y: -42 * h, rot: 360 * f, pit: 4 * a };
    }
    case "T3": {
      const n = Math.min(2, Math.floor(t / 0.95));
      const u = t - n * 0.95;
      const on = pulse(t, 0, 0.25, 2.8, 3.2);
      return { s: 1 + 0.1 * on, l: 1 - 0.4 * on, r: 1 - 0.4 * on, yaw: on * mix(-0.42, 0.42, ease(u, 0.1, 0.75)), pit: on * (n * 4 - 2) };
    }
    case "T4": {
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
    }
    case "E1": {
      const w = (2 * PI * t) / 4;
      return { x: 17 * sin(w), y: -13 - 7 * sin(2 * w), rot: 7 * cos(w), yaw: 0.24 * cos(w), pit: -3, hr: -9 * cos(w) };
    }
    case "E3": {
      const down = pulse(t, 0.2, 0.6, 2.7, 2.95);
      const hid = pulse(t, 0.3, 0.65, 0.95, 1.3);
      const p = pulse(t, 2.75, 2.95, 3.05, 3.4);
      return {
        y: 32 * down + 46 * hid - 12 * p,
        yaw: 0.45 * (-pulse(t, 1.35, 1.6, 1.9, 2.15) + pulse(t, 1.95, 2.2, 2.5, 2.75)),
        pit: -6 * pulse(t, 1, 1.3, 2.6, 2.8),
        hy: 1 + 0.3 * p,
      };
    }
    case "E4": {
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
    }
    case "S1": {
      const w = (2 * PI * t) / 1.3;
      const a = Math.max(0, sin(w));
      const b = Math.max(0, -sin(w));
      return { b1y: -9.5 * a * a, b2y: -9.5 * b * b, tilt: 3.5 * sin(w), pit: -5, yaw: -0.14 * sin(w) };
    }
    case "S2": {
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
    }
    case "S3": {
      const k = ease(t, 0, 0.12) * Math.exp(-1.05 * t) * (1 - ease(t, 2.3, 2.8));
      const w = sin((2 * PI * t) / 0.7);
      return { q: 0.34 * k * w, tilt: 15 * k * sin((2 * PI * t) / 0.93), b1y: 6 * k * w, b2y: -6 * k * w, pit: -3 * k };
    }
    case "S4": {
      const a = pulse(t, 0.2, 0.65, 1.6, 2.05);
      const b = pulse(t, 2.05, 2.5, 3.4, 3.85);
      return { tilt: -13 * a + 13 * b, b2y: -8.5 * a, b1y: -8.5 * b, yaw: 0.34 * a - 0.34 * b, pit: -6 * (a + b) };
    }
    case "G1": {
      const a = pulse(t, 0.1, 0.6, 0.75, 1.3);
      const b = pulse(t, 0.8, 1.4, 2.7, 3.4);
      return { hy: 1 - 0.75 * a + 0.7 * b, hx: 1 - 0.4 * a + 0.12 * b, hr: 13 * b * sin((t - 1) * 4.4), pit: 4 * a - 8 * b, q: 0.07 * a };
    }
    case "G2": {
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
    }
    case "G3": {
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
    }
    case "G4": {
      const a = pulse(t, 0.2, 1.7, 2, 3.7);
      return {
        s: 1 + 0.15 * a,
        q: -0.03 * a,
        l: 1 - 0.85 * pulse(t, 0.5, 1.2, 3, 3.6),
        r: 1 - 0.85 * pulse(t, 0.5, 1.2, 3, 3.6),
        hr: pulse(t, 2, 2.2, 3.2, 3.7) * 9 * sin(t * 12),
        hy: 1 + 0.18 * a,
      };
    }
  }
}

function isRigShowingDots(rig: WorkletRigState): boolean {
  "worklet";
  return rig.phase === "typing" || (rig.phase === "thinking" && rig.thinkingSubphase === "dots");
}

function normalizeWrapChannels(rig: WorkletRigState): void {
  "worklet";
  while (rig.ch.rot.x > 180) rig.ch.rot.x -= 360;
  while (rig.ch.rot.x < -180) rig.ch.rot.x += 360;
  if (rig.ch.b1x.x > 23) {
    rig.ch.b1x.x -= 46;
    rig.ch.b2x.x += 46;
  }
}

function dotHop(t: number, index: 0 | 1 | 2): number {
  "worklet";
  const v = Math.sin((t * 1.15 - index * 0.15) * 2 * Math.PI);
  return t > 0.32 && v > 0 ? v * v * clamp((t - 0.32) * 4) : 0;
}

function mulMat(m1: WorkletMatrix2D, m2: WorkletMatrix2D): WorkletMatrix2D {
  "worklet";
  return [
    m1[0] * m2[0] + m1[2] * m2[1],
    m1[1] * m2[0] + m1[3] * m2[1],
    m1[0] * m2[2] + m1[2] * m2[3],
    m1[1] * m2[2] + m1[3] * m2[3],
    m1[0] * m2[4] + m1[2] * m2[5] + m1[4],
    m1[1] * m2[4] + m1[3] * m2[5] + m1[5],
  ];
}

function tMat(tx: number, ty: number): WorkletMatrix2D {
  "worklet";
  return [1, 0, 0, 1, tx, ty];
}

function sMat(sx: number, sy: number): WorkletMatrix2D {
  "worklet";
  return [sx, 0, 0, sy, 0, 0];
}

function rMat(deg: number): WorkletMatrix2D {
  "worklet";
  const rad = (deg * Math.PI) / 180;
  const c = Math.cos(rad);
  const s = Math.sin(rad);
  return [c, s, -s, c, 0, 0];
}

/** Creates a serializable rig seeded identically to `@opensecond/bot-icons/motion`. */
export function createWorkletRig(role: BotCastRole, options: CreateWorkletRigOptions = {}): WorkletRigState {
  "worklet";
  const phase: ThinkingPhase = options.phase ?? "thinking";
  const initialSeed = options.seed !== undefined ? options.seed >>> 0 : 17;
  const ch = {} as Record<WorkletChannelKey, WorkletSpringChannel>;
  for (let i = 0; i < CHANNEL_KEYS.length; i += 1) {
    const k = CHANNEL_KEYS[i]!;
    const def = channelDefault(k);
    ch[k] = { x: def, v: 0, g: def };
  }

  const rig: WorkletRigState = {
    role,
    moveCode: "M1",
    phase,
    thinkingSubphase: phase === "typing" ? "dots" : "move",
    subphaseElapsed: 0,
    clk: 0,
    moveElapsed: 0,
    phaseElapsed: 0,
    hopClock: 0,
    spinAngle: 0,
    clipFloor: false,
    blinkTimer: 1,
    rotationsCompleted: 0,
    rngState: initialSeed,
    ch,
  };

  if (options.initialMove && roleOfMove(options.initialMove) === role) {
    rig.moveCode = options.initialMove;
  } else {
    rig.moveCode = pickInitialMove(role, nextRandom(rig));
  }

  const period = movePeriod(rig.moveCode);
  const clk = options.clockOffset !== undefined ? ((options.clockOffset % period) + period) % period : 0;
  rig.clk = clk;

  if (phase === "thinking" && clk > 0) {
    const pose = evaluateMovePose(rig.moveCode, clk);
    for (let i = 0; i < CHANNEL_KEYS.length; i += 1) {
      const k = CHANNEL_KEYS[i]!;
      const v = pose[k];
      if (v !== undefined) {
        rig.ch[k].x = v;
        rig.ch[k].g = v;
      }
    }
  } else if (phase === "typing") {
    rig.ch.t.x = 1;
    rig.ch.t.g = 1;
  } else if (phase === "done") {
    rig.ch.hp.x = 1;
    rig.ch.hp.g = 1;
  }

  rig.clipFloor = phase === "thinking" && rig.moveCode === "E3" && rig.ch.y.x > 0.5;
  rig.blinkTimer = 1 + nextRandom(rig) * 3;
  return rig;
}

/** Switches a worklet rig cleanly between `"thinking"`, `"typing"`, and `"done"`. */
export function setWorkletRigPhase(rig: WorkletRigState, nextPhase: ThinkingPhase): void {
  "worklet";
  if (rig.phase === nextPhase) return;
  const prevPhase = rig.phase;
  const wasShowingDots = isRigShowingDots(rig);
  const wasInMove = prevPhase === "thinking" && rig.thinkingSubphase === "move";
  if (wasInMove) normalizeWrapChannels(rig);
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
      rig.moveCode = pickNextMove(rig.role, rig.moveCode, false, nextRandom(rig));
    }
  }
}

/** Advances the spring rig on the UI thread with the exact 1.2s/2.4s cadence and substepping. */
export function advanceWorkletRig(rig: WorkletRigState, rawDtSec: number): void {
  "worklet";
  const MAX_FRAME_DT = 0.05;
  const MAX_SUBSTEP_DT = 0.006;
  const MOVE_DURATION_S = 1.2;
  const DOTS_DURATION_S = 2.4;
  let rem = Math.min(MAX_FRAME_DT, Math.max(0, rawDtSec));
  while (rem > 0) {
    const h = Math.min(rem, MAX_SUBSTEP_DT);
    rig.phaseElapsed += h;
    rig.hopClock += h;
    rig.spinAngle += h * 19;
    rig.blinkTimer -= h;
    if (rig.blinkTimer < -0.2) {
      rig.blinkTimer = 2.2 + nextRandom(rig) * 3;
    }

    let p: WorkletMovePose = {};
    if (rig.phase === "thinking" && rig.thinkingSubphase === "move") {
      if (rig.moveElapsed < 0.02 && rig.ch.rot.x > 180) {
        rig.ch.rot.x -= 360;
      }
      rig.clk += h;
      rig.moveElapsed += h;
      rig.subphaseElapsed += h;
      const period = movePeriod(rig.moveCode);
      if (rig.clk >= period) {
        rig.clk -= period;
        if (rig.moveCode === "S2") {
          rig.ch.b1x.x -= 46;
          rig.ch.b2x.x += 46;
        }
        if (rig.moveCode === "T2") {
          rig.ch.rot.x -= 360;
        }
      }
      if (rig.subphaseElapsed >= MOVE_DURATION_S - 1e-4) {
        normalizeWrapChannels(rig);
        rig.thinkingSubphase = "dots";
        rig.subphaseElapsed = 0;
        if (rig.ch.t.x <= 0.02) {
          rig.hopClock = 0;
        }
        p = { t: 1 };
      } else {
        p = evaluateMovePose(rig.moveCode, rig.clk);
      }
    } else if (rig.phase === "thinking" && rig.thinkingSubphase === "dots") {
      rig.subphaseElapsed += h;
      if (rig.subphaseElapsed >= DOTS_DURATION_S - 1e-4) {
        normalizeWrapChannels(rig);
        rig.thinkingSubphase = "move";
        rig.subphaseElapsed = 0;
        rig.clk = 0;
        rig.moveElapsed = 0;
        const allowRare = isCalmMove(rig.moveCode) && rig.rotationsCompleted >= 1;
        rig.moveCode = pickNextMove(rig.role, rig.moveCode, allowRare, nextRandom(rig));
        rig.rotationsCompleted += 1;
        p = evaluateMovePose(rig.moveCode, rig.clk);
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

    for (let i = 0; i < CHANNEL_KEYS.length; i += 1) {
      const k = CHANNEL_KEYS[i]!;
      const a = rig.ch[k];
      const isSwap = k === "t";
      const target = p[k];
      a.g = target !== undefined ? target : channelDefault(k);
      a.v += ((isSwap ? 125 : 310) * (a.g - a.x) - (isSwap ? 18.5 : 33) * a.v) * h;
      a.x += a.v * h;
    }

    const inMove = rig.phase === "thinking" && rig.thinkingSubphase === "move";
    rig.clipFloor = (rig.moveCode === "E3" && inMove) || (rig.clipFloor && rig.ch.y.x > 0.5);

    rem -= h;
  }
}

/** Samples SVG affine matrices and opacities from a worklet rig state. */
export function sampleWorkletFrameMatrices(rig: WorkletRigState, calmTypingDots: boolean): WorkletFrameMatrices {
  "worklet";
  const BOT_DOT_RADIUS = 12.6;
  const sin = Math.sin;
  const cos = Math.cos;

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
  const bp = rig.blinkTimer < 0 ? sin(clamp(-rig.blinkTimer / 0.2) * Math.PI) : 0;

  const hk = clamp(1 - t * 1.15, 0, 1.1);
  const hairScaleY = nonSingularScale(Math.max(0.05, rig.ch.hy.x + clamp(rig.ch.y.v * 0.0016, -0.2, 0.3)) * hk);
  const hairRot = rig.ch.hr.x + clamp(-rig.ch.yaw.v * 2 - rig.ch.x.v * 0.07, -16, 16);
  const hairScaleX = nonSingularScale(rig.ch.hx.x * (0.5 + 0.5 * hk) * mix(1, cos(rig.spinAngle), clamp(rig.ch.spin.x)));
  const hairOpacity = clamp(hk * 4, 0, 1);

  const eyeOpacity = clamp(1 - t * 1.7) * clamp((1 - h) * 4, 0, 1);
  const leftA = yaw - 0.335;
  const leftC = Math.max(0, cos(leftA));
  const leftZ = rig.ch.el.x;
  const leftLid = clamp(rig.ch.l.x * (1 - 0.93 * bp), 0.07, 1.3) * (1 - h);
  const leftEyeMatrix = mulMat(
    tMat(35 * sin(leftA), -2 + rig.ch.pit.x),
    sMat(nonSingularScale((leftC / 0.944) * leftZ), nonSingularScale(leftLid * leftZ)),
  );

  const rightA = yaw + 0.335;
  const rightC = Math.max(0, cos(rightA));
  const rightZ = rig.ch.er.x;
  const rightLid = clamp(rig.ch.r.x * (1 - 0.93 * bp), 0.07, 1.3) * (1 - h);
  const rightEyeMatrix = mulMat(
    tMat(35 * sin(rightA), -2 + rig.ch.pit.x),
    sMat(nonSingularScale((rightC / 0.944) * rightZ), nonSingularScale(rightLid * rightZ)),
  );

  const dotsVisible = t1 > 0.02;
  const dotRadius = dotsVisible ? Math.max(0, BOT_DOT_RADIUS * t1) : 0;
  const dotScale = nonSingularScale(dotRadius / BOT_DOT_RADIUS);
  const inMove = rig.phase === "thinking" && rig.thinkingSubphase === "move";
  const visualPhase: ThinkingVisualPhase = rig.phase === "done" ? "done" : isRigShowingDots(rig) ? "dots" : "move";

  let rm = tMat(bx, by);
  rm = mulMat(rm, sMat(scale, scale));
  rm = mulMat(rm, tMat(0, 35));
  rm = mulMat(rm, rMat(rig.ch.tilt.x * (1 - t1)));
  rm = mulMat(rm, tMat(0, -35));
  rm = mulMat(rm, rMat(rig.ch.rot.x));
  rm = mulMat(rm, tMat(0, 35));
  rm = mulMat(rm, sMat(nonSingularScale(1 + q), nonSingularScale(1 - q)));
  rm = mulMat(rm, tMat(0, -35));

  let hm = tMat(sin(yaw) * 4, -29);
  hm = mulMat(hm, rMat(hairRot));
  hm = mulMat(hm, sMat(hairScaleX, hairScaleY));
  hm = mulMat(hm, tMat(0, 29));

  return {
    clipFloor: rig.clipFloor || (rig.moveCode === "E3" && inMove),
    visualPhase,
    rigMatrix: rm,
    rigOpacity: calmTypingDots ? 0.55 : 1,
    hairMatrix: hm,
    hairOpacity,
    bun1Matrix: tMat(rig.ch.b1x.x, rig.ch.b1y.x),
    bun2Matrix: tMat(rig.ch.b2x.x, rig.ch.b2y.x),
    leftEyeMatrix,
    leftEyeOpacity: eyeOpacity,
    rightEyeMatrix,
    rightEyeOpacity: eyeOpacity,
    happyMatrix: tMat(33 * sin(yaw), rig.ch.pit.x),
    happyOpacity: h * clamp(1 - t * 1.7),
    dot2Matrix: [dotScale, 0, 0, dotScale, dotsVisible ? bx + 34 * t : 0, dotsVisible ? 20 * t - b1 * 15 : 0],
    dot2Opacity: dotsVisible ? (calmTypingDots ? 0.78 : 1) : 0,
    dot3Matrix: [dotScale, 0, 0, dotScale, dotsVisible ? bx + 68 * t : 0, dotsVisible ? 20 * t - b2 * 15 : 0],
    dot3Opacity: dotsVisible ? 1 : 0,
  };
}

/** Converts a static `ThinkingFrame` into serializable matrices for Reduce Motion and `still` badges. */
export function buildStaticWorkletFrameMatrices(frame: ThinkingFrame, calmTypingDots: boolean): WorkletFrameMatrices {
  "worklet";
  const BOT_DOT_RADIUS = 12.6;
  let rm = tMat(frame.bx, frame.by);
  rm = mulMat(rm, sMat(frame.scale, frame.scale));
  rm = mulMat(rm, tMat(0, 35));
  rm = mulMat(rm, rMat(frame.tilt));
  rm = mulMat(rm, tMat(0, -35));
  rm = mulMat(rm, rMat(frame.rot));
  rm = mulMat(rm, tMat(0, 35));
  rm = mulMat(rm, sMat(frame.squashX, frame.squashY));
  rm = mulMat(rm, tMat(0, -35));

  let hm = tMat(frame.hairShiftX, -29);
  hm = mulMat(hm, rMat(frame.hairRot));
  hm = mulMat(hm, sMat(frame.hairScaleX, frame.hairScaleY));
  hm = mulMat(hm, tMat(0, 29));

  const d2Scale = nonSingularScale(frame.dot2.r / BOT_DOT_RADIUS);
  const d3Scale = nonSingularScale(frame.dot3.r / BOT_DOT_RADIUS);

  return {
    clipFloor: frame.clipFloor,
    visualPhase: frame.visualPhase,
    rigMatrix: rm,
    rigOpacity: calmTypingDots ? 0.55 : 1,
    hairMatrix: hm,
    hairOpacity: frame.hairOpacity,
    bun1Matrix: tMat(frame.bun1X, frame.bun1Y),
    bun2Matrix: tMat(frame.bun2X, frame.bun2Y),
    leftEyeMatrix: mulMat(tMat(frame.leftEye.tx, frame.leftEye.ty), sMat(frame.leftEye.sx, frame.leftEye.sy)),
    leftEyeOpacity: frame.leftEye.opacity,
    rightEyeMatrix: mulMat(tMat(frame.rightEye.tx, frame.rightEye.ty), sMat(frame.rightEye.sx, frame.rightEye.sy)),
    rightEyeOpacity: frame.rightEye.opacity,
    happyMatrix: tMat(frame.happyTx, frame.happyTy),
    happyOpacity: frame.happyOpacity,
    dot2Matrix: [d2Scale, 0, 0, d2Scale, frame.dot2.cx, frame.dot2.cy],
    dot2Opacity: frame.dot2.visible ? (calmTypingDots ? 0.78 : 1) : 0,
    dot3Matrix: [d3Scale, 0, 0, d3Scale, frame.dot3.cx, frame.dot3.cy],
    dot3Opacity: frame.dot3.visible ? 1 : 0,
  };
}
