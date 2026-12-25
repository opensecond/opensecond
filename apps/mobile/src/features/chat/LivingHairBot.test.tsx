import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { BotCastRole } from "@opensecond/bot-icons";
import {
  advanceThinkingRig,
  createThinkingRig,
  dotMatrix,
  eyeMatrix,
  hairMatrix,
  rigMatrix,
  sampleThinkingFrame,
  setThinkingRigPhase,
  translateMatrix,
} from "@opensecond/bot-icons/motion";
import { advanceWorkletRig, createWorkletRig, sampleWorkletFrameMatrices, setWorkletRigPhase } from "./hairBotWorklet";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const harness = vi.hoisted(() => ({
  reduced: false,
  appState: "active",
  frameCallbacks: [] as ((info: { timeSincePreviousFrame: number | null; timestamp: number }) => void)[],
  autostarts: [] as (boolean | undefined)[],
  setActive: vi.fn(),
  animatedPropUpdaters: [] as (() => Record<string, unknown>)[],
  sharedValues: [] as { value: unknown }[],
  effects: [] as (() => void)[],
  runOnJSCalls: [] as unknown[],
}));

vi.mock("react", async () => {
  const actual = await vi.importActual<typeof import("react")>("react");
  return {
    ...actual,
    useEffect: (fn: () => void) => {
      harness.effects.push(fn);
    },
  };
});

vi.mock("react-native", () => ({
  AppState: {
    get currentState() {
      return harness.appState;
    },
    addEventListener: () => ({ remove: () => undefined }),
  },
  StyleSheet: { create: <T,>(s: T) => s },
  View: ({ children, testID, accessibilityLabel }: { children?: ReactNode; testID?: string; accessibilityLabel?: string }) => (
    <div data-testid={testID} aria-label={accessibilityLabel}>
      {children}
    </div>
  ),
}));

vi.mock("react-native-reanimated", () => ({
  default: {
    createAnimatedComponent: (Comp: unknown) => Comp,
  },
  runOnJS:
    <T extends (...args: unknown[]) => unknown>(fn: T) =>
    (...args: Parameters<T>) => {
      harness.runOnJSCalls.push(args);
      return fn(...args);
    },
  useReducedMotion: () => harness.reduced,
  useSharedValue: <T,>(v: T) => {
    const sv = { value: v };
    harness.sharedValues.push(sv);
    return sv;
  },
  useFrameCallback: (cb: (info: { timeSincePreviousFrame: number | null; timestamp: number }) => void, autostart?: boolean) => {
    harness.frameCallbacks.push(cb);
    harness.autostarts.push(autostart);
    return { setActive: harness.setActive, isActive: Boolean(autostart), callbackId: 1 };
  },
  useAnimatedProps: (updater: () => Record<string, unknown>) => {
    harness.animatedPropUpdaters.push(updater);
    return updater();
  },
}));

vi.mock("react-native-svg", () => {
  const Svg = ({ children, width, height, viewBox }: { children?: ReactNode; width?: number; height?: number; viewBox?: string }) => (
    <svg width={width} height={height} viewBox={viewBox}>
      {children}
    </svg>
  );
  const Defs = ({ children }: { children?: ReactNode }) => <defs>{children}</defs>;
  const ClipPath = ({ children, id }: { children?: ReactNode; id?: string }) => <clipPath id={id}>{children}</clipPath>;
  const G = ({
    children,
    transform,
    opacity,
    clipPath,
  }: {
    children?: ReactNode;
    transform?: string;
    opacity?: number;
    clipPath?: string;
  }) => (
    <g transform={transform} opacity={opacity} clipPath={clipPath}>
      {children}
    </g>
  );
  const Path = ({ d, fill, testID }: { d?: string; fill?: string; testID?: string }) => <path data-testid={testID} d={d} fill={fill} />;
  const Rect = ({ x, y, width, height }: { x?: number; y?: number; width?: number; height?: number }) => (
    <rect x={x} y={y} width={width} height={height} />
  );
  const Circle = ({ cx, cy, r, fill }: { cx?: number | string; cy?: number | string; r?: number | string; fill?: string }) => (
    <circle cx={cx} cy={cy} r={r} fill={fill} />
  );
  const Ellipse = ({ rx, ry, fill }: { rx?: number; ry?: number; fill?: string }) => <ellipse rx={rx} ry={ry} fill={fill} />;
  const RadialGradient = ({ children, id }: { children?: ReactNode; id?: string }) => <radialGradient id={id}>{children}</radialGradient>;
  const LinearGradient = ({ children, id }: { children?: ReactNode; id?: string }) => <linearGradient id={id}>{children}</linearGradient>;
  const Stop = ({ offset }: { offset?: string }) => <stop offset={offset} />;
  return { default: Svg, Svg, Defs, ClipPath, G, Path, Rect, Circle, Ellipse, RadialGradient, LinearGradient, Stop };
});

vi.mock("@/theme", () => ({
  useTheme: () => ({ scheme: "light" }),
}));

const { LivingHairBot } = await import("./LivingHairBot");

function expectMatricesClose(actual: readonly number[], expected: readonly number[], eps = 1e-6) {
  expect(actual).toHaveLength(expected.length);
  for (let i = 0; i < actual.length; i += 1) {
    expect(Math.abs(actual[i]! - expected[i]!)).toBeLessThanOrEqual(eps);
  }
}

describe("hairBotWorklet parity with @opensecond/bot-icons/motion", () => {
  const roles: BotCastRole[] = ["lead", "coder", "scout", "everyday", "guard"];

  it("matches spring positions and SVG matrices across all 5 roles, phases, and clock offsets", () => {
    for (const role of roles) {
      const refRig = createThinkingRig(role, { seed: 42, clockOffset: 0.45 });
      const workletRig = createWorkletRig(role, { seed: 42, clockOffset: 0.45 });

      for (let step = 0; step < 30; step += 1) {
        if (step === 10) {
          setThinkingRigPhase(refRig, "typing");
          setWorkletRigPhase(workletRig, "typing");
        } else if (step === 20) {
          setThinkingRigPhase(refRig, "done");
          setWorkletRigPhase(workletRig, "done");
        }
        advanceThinkingRig(refRig, 1 / 60);
        advanceWorkletRig(workletRig, 1 / 60);

        const refFrame = sampleThinkingFrame(refRig);
        const wFrame = sampleWorkletFrameMatrices(workletRig, false);
        expect(wFrame.clipFloor).toBe(refFrame.clipFloor);
        expect(wFrame.visualPhase).toBe(refFrame.visualPhase);
        expectMatricesClose(wFrame.rigMatrix, rigMatrix(refFrame));
        expectMatricesClose(wFrame.hairMatrix, hairMatrix(refFrame));
        expectMatricesClose(wFrame.bun1Matrix, translateMatrix(refFrame.bun1X, refFrame.bun1Y));
        expectMatricesClose(wFrame.bun2Matrix, translateMatrix(refFrame.bun2X, refFrame.bun2Y));
        expectMatricesClose(wFrame.leftEyeMatrix, eyeMatrix(refFrame.leftEye));
        expectMatricesClose(wFrame.rightEyeMatrix, eyeMatrix(refFrame.rightEye));
        expectMatricesClose(wFrame.happyMatrix, translateMatrix(refFrame.happyTx, refFrame.happyTy));
        expectMatricesClose(wFrame.dot2Matrix, dotMatrix(refFrame.dot2));
        expectMatricesClose(wFrame.dot3Matrix, dotMatrix(refFrame.dot3));
      }
    }
  });

  it("latches clipFloor for scout peek move E3", () => {
    const workletRig = createWorkletRig("scout", { initialMove: "E3", clockOffset: 0.8 });
    const frame = sampleWorkletFrameMatrices(workletRig, false);
    expect(frame.clipFloor).toBe(true);
  });
});

describe("LivingHairBot Reanimated UI-thread wiring", () => {
  beforeEach(() => {
    harness.reduced = false;
    harness.appState = "active";
    harness.frameCallbacks = [];
    harness.autostarts = [];
    harness.setActive.mockReset();
    harness.animatedPropUpdaters = [];
    harness.sharedValues = [];
    harness.effects = [];
    harness.runOnJSCalls = [];
  });

  it("drives animation via useFrameCallback with autostart=false and never calls requestAnimationFrame", () => {
    const rafSpy = vi.fn();
    vi.stubGlobal("requestAnimationFrame", rafSpy);
    try {
      renderToStaticMarkup(<LivingHairBot role="lead" name="Maya" clockOffset={0.6} />);
      expect(rafSpy).not.toHaveBeenCalled();
      expect(harness.frameCallbacks).toHaveLength(1);
      expect(harness.autostarts).toEqual([false]);

      for (const eff of harness.effects) eff();
      expect(harness.setActive).toHaveBeenCalledWith(true);

      const beforeRig = (harness.animatedPropUpdaters[0]!().matrix as number[]).slice();
      harness.frameCallbacks[0]!({ timeSincePreviousFrame: 16.67, timestamp: 100 });
      const afterRig = harness.animatedPropUpdaters[0]!().matrix as number[];
      expect(afterRig).not.toEqual(beforeRig);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("pauses frame callback when paused, still, reduced-motion, or backgrounded", () => {
    const cases: { name: string; props: Record<string, unknown>; reduced?: boolean; appState?: string }[] = [
      { name: "paused", props: { paused: true } },
      { name: "still", props: { still: true } },
      { name: "reduced", props: {}, reduced: true },
      { name: "backgrounded", props: {}, appState: "background" },
    ];
    for (const c of cases) {
      harness.effects = [];
      harness.setActive.mockReset();
      harness.reduced = Boolean(c.reduced);
      harness.appState = c.appState ?? "active";
      renderToStaticMarkup(<LivingHairBot role="coder" name="Theo" {...c.props} />);
      for (const eff of harness.effects) eff();
      expect(harness.setActive, c.name).toHaveBeenLastCalledWith(false);
    }
  });

  it("seeds a non-identity pose at frame 0 when clockOffset is provided", () => {
    const baseline = renderToStaticMarkup(<LivingHairBot role="lead" name="Maya" initialMove="M3" clockOffset={0} />);
    const offset = renderToStaticMarkup(<LivingHairBot role="lead" name="Maya" initialMove="M3" clockOffset={0.43} />);
    expect(offset).not.toBe(baseline);
  });

  it("renders static reduced-motion viewBox and calm typing dots", () => {
    harness.reduced = true;
    const html = renderToStaticMarkup(<LivingHairBot role="lead" name="Maya" phase="typing" />);
    expect(html).toContain('viewBox="-52 -61 104 104"');
    expect(html).toContain('opacity="0.55"');
    expect(html).toContain('opacity="0.78"');
  });
});
