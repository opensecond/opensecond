import { describe, expect, it } from "vitest";
import { BOT_CAST_ROLES } from "./cast";
import {
  BOT_DOT_RADIUS,
  BOT_HAPPY_EYES_PATH,
  BOT_MOTION_VIEW_BOX,
  SPACE_BUN_LEFT_PATH,
  SPACE_BUN_RIGHT_PATH,
  THINKING_CADENCE,
  THINKING_DOTS_DURATION_S,
  THINKING_MOVES,
  THINKING_MOVES_BY_ROLE,
  THINKING_MOVE_DURATION_S,
  advanceThinkingRig,
  createSeededRandom,
  createThinkingRig,
  dotMatrix,
  eyeMatrix,
  formatEyeTransform,
  formatHairTransform,
  formatMatrixSvg,
  formatRigTransform,
  getThinkingMovesForRole,
  hairMatrix,
  isSpaceBunsStyle,
  pickInitialThinkingMove,
  pickNextThinkingMove,
  rigMatrix,
  sampleThinkingFrame,
  setThinkingRigPhase,
  staticThinkingFrame,
  type Matrix2D,
} from "./motion";

function determinant(m: Matrix2D): number {
  return m[0] * m[3] - m[1] * m[2];
}

function applyPoint(m: Matrix2D, x: number, y: number): [number, number] {
  return [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];
}

describe("@opensecond/bot-icons/motion", () => {
  it("contains exactly the 18 approved moves with M2 and E2 omitted", () => {
    const codes = THINKING_MOVES.map((m) => m.code);
    expect(codes).toEqual(["M1", "M3", "M4", "T1", "T2", "T3", "T4", "E1", "E3", "E4", "S1", "S2", "S3", "S4", "G1", "G2", "G3", "G4"]);
    expect(codes).not.toContain("M2");
    expect(codes).not.toContain("E2");
    expect(THINKING_MOVES_BY_ROLE.lead.map((m) => m.code)).toEqual(["M1", "M3", "M4"]);
    expect(THINKING_MOVES_BY_ROLE.coder.map((m) => m.code)).toEqual(["T1", "T2", "T3", "T4"]);
    expect(THINKING_MOVES_BY_ROLE.scout.map((m) => m.code)).toEqual(["E1", "E3", "E4"]);
    expect(THINKING_MOVES_BY_ROLE.everyday.map((m) => m.code)).toEqual(["S1", "S2", "S3", "S4"]);
    expect(THINKING_MOVES_BY_ROLE.guard.map((m) => m.code)).toEqual(["G1", "G2", "G3", "G4"]);
    for (const role of BOT_CAST_ROLES) {
      expect(getThinkingMovesForRole(role)).toBe(THINKING_MOVES_BY_ROLE[role]);
    }
    expect(BOT_HAPPY_EYES_PATH).toBe("M-17 1 Q-11.5 -8 -6 1 M6 1 Q11.5 -8 17 1");
    expect(SPACE_BUN_LEFT_PATH).toMatch(/^M-34 -30/);
    expect(SPACE_BUN_RIGHT_PATH).toMatch(/^M12 -30/);
    expect(isSpaceBunsStyle("B3")).toBe(true);
    expect(isSpaceBunsStyle("A1")).toBe(false);
  });

  it(
    "produces zero orbiting dots, finite non-singular matrices, and bounded geometry across all 18 moves at 60fps",
    { timeout: 20_000 },
    () => {
      expect(BOT_MOTION_VIEW_BOX).toBe("-76 -104 152 152");
      for (const move of THINKING_MOVES) {
        const rig = createThinkingRig(move.role, { initialMove: move.code, seed: 42 });
        const steps = Math.ceil((move.period * 2) / (1 / 60));
        let minX = Infinity;
        let maxX = -Infinity;
        let minY = Infinity;
        let maxY = -Infinity;

        for (let i = 0; i < steps; i++) {
          advanceThinkingRig(rig, 1 / 60, { rotateMoves: false, alternateTyping: false });
          const frame = sampleThinkingFrame(rig);
          expect(frame.dot2.visible).toBe(false);
          expect(frame.dot3.visible).toBe(false);
          expect(frame.dot2.r).toBe(0);
          expect(frame.dot3.r).toBe(0);
          expect(frame.happyOpacity).toBe(0);

          const rm = rigMatrix(frame);
          const hm = hairMatrix(frame);
          const lm = eyeMatrix(frame.leftEye);
          const em = eyeMatrix(frame.rightEye);
          const d2m = dotMatrix(frame.dot2);
          const d3m = dotMatrix(frame.dot3);
          for (const m of [rm, hm, lm, em, d2m, d3m]) {
            for (const val of m) expect(Number.isFinite(val)).toBe(true);
            expect(Math.abs(determinant(m))).toBeGreaterThan(1e-7);
          }

          const [cx, cy] = applyPoint(rm, 0, 0);
          if (!frame.clipFloor) {
            minX = Math.min(minX, cx - 35 * frame.scale);
            maxX = Math.max(maxX, cx + 35 * frame.scale);
            minY = Math.min(minY, cy - 35 * frame.scale);
            maxY = Math.max(maxY, cy + 35 * frame.scale);
          }
          expect(formatMatrixSvg(rm)).toMatch(/^matrix\(/);
          expect(formatRigTransform(frame)).toContain("translate(");
          expect(formatHairTransform(frame)).toContain("rotate(");
          expect(formatEyeTransform(frame.leftEye)).toContain("scale(");
        }

        if (move.code !== "E3") {
          expect(minX).toBeGreaterThanOrEqual(-76);
          expect(maxX).toBeLessThanOrEqual(76);
          expect(minY).toBeGreaterThanOrEqual(-104);
          expect(maxY).toBeLessThanOrEqual(48);
        }
      }
    },
  );

  it("wraps Theo T2 forward without unwinding backwards and Sam S2 buns smoothly across cycles", () => {
    const t2 = createThinkingRig("coder", { initialMove: "T2", seed: 7 });
    let prevRot = 0;
    let maxStepDeg = 0;
    for (let i = 0; i < Math.ceil(6.0 / (1 / 60)); i++) {
      advanceThinkingRig(t2, 1 / 60, { rotateMoves: false, alternateTyping: false });
      const f = sampleThinkingFrame(t2);
      const unwrappedDelta = f.rot - prevRot;
      // Only a clean 360° wrap reset is permitted; never a backwards unwind across frames.
      if (unwrappedDelta < -180) {
        expect(Math.abs(unwrappedDelta + 360)).toBeLessThan(25);
      } else {
        maxStepDeg = Math.max(maxStepDeg, Math.abs(unwrappedDelta));
      }
      prevRot = f.rot;
    }
    expect(maxStepDeg).toBeLessThan(35);

    const s2 = createThinkingRig("everyday", { initialMove: "S2", seed: 9 });
    let prevBun1 = 0;
    let swapped = false;
    for (let i = 0; i < Math.ceil(4.2 / (1 / 60)); i++) {
      advanceThinkingRig(s2, 1 / 60, { rotateMoves: false, alternateTyping: false });
      const f = sampleThinkingFrame(s2);
      if (f.bun1X > 25) swapped = true;
      const diff = Math.abs(f.bun1X - prevBun1);
      if (diff > 23) {
        expect(Math.abs(diff - 46)).toBeLessThan(6);
      }
      prevBun1 = f.bun1X;
    }
    expect(swapped).toBe(true);
  });

  it("enables floor clip only for Elena E3 peeks and keeps hysteresis until she rises back up", () => {
    const e3 = createThinkingRig("scout", { initialMove: "E3", seed: 1 });
    for (let i = 0; i < 36; i++) advanceThinkingRig(e3, 1 / 60, { rotateMoves: false, alternateTyping: false });
    expect(e3.ch.y.x).toBeGreaterThan(20);
    expect(sampleThinkingFrame(e3).clipFloor).toBe(true);
    setThinkingRigPhase(e3, "typing");
    advanceThinkingRig(e3, 1 / 60, { rotateMoves: false, alternateTyping: false });
    expect(sampleThinkingFrame(e3).clipFloor).toBe(true);
    for (let i = 0; i < 90; i++) advanceThinkingRig(e3, 1 / 60, { rotateMoves: false, alternateTyping: false });
    expect(sampleThinkingFrame(e3).clipFloor).toBe(false);

    const e1 = createThinkingRig("scout", { initialMove: "E1", seed: 1 });
    for (let i = 0; i < 36; i++) advanceThinkingRig(e1, 1 / 60, { rotateMoves: false, alternateTyping: false });
    expect(sampleThinkingFrame(e1).clipFloor).toBe(false);
  });

  it("keeps dot hops continuous on exit, G2 spin continuous, and happy smile tracking face yaw/pitch", () => {
    const rig = createThinkingRig("lead", { initialMove: "M4", seed: 3 });
    setThinkingRigPhase(rig, "typing");
    for (let i = 0; i < 45; i++) advanceThinkingRig(rig, 1 / 60);
    const beforeExit = sampleThinkingFrame(rig);
    setThinkingRigPhase(rig, "done");
    advanceThinkingRig(rig, 1 / 60);
    const afterExit = sampleThinkingFrame(rig);
    expect(Math.abs(afterExit.dot3.cy - beforeExit.dot3.cy)).toBeLessThan(4);

    // Move face off-center and confirm smile arcs follow yaw/pitch.
    const m4 = createThinkingRig("lead", { initialMove: "M4", seed: 5 });
    for (let i = 0; i < 50; i++) advanceThinkingRig(m4, 1 / 60, { rotateMoves: false, alternateTyping: false });
    const f4 = sampleThinkingFrame(m4);
    expect(Math.abs(f4.happyTx)).toBeGreaterThan(2);
    expect(Math.abs(f4.happyTy)).toBeGreaterThan(0.1);

    // Confirm G2 spinAngle advances smoothly without resetting with clk.
    const g2 = createThinkingRig("guard", { initialMove: "G2", seed: 8 });
    for (let i = 0; i < 60; i++) advanceThinkingRig(g2, 1 / 60, { rotateMoves: false, alternateTyping: false });
    const spinBefore = g2.spinAngle;
    setThinkingRigPhase(g2, "typing");
    advanceThinkingRig(g2, 1 / 60, { rotateMoves: false, alternateTyping: false });
    expect(g2.spinAngle).toBeGreaterThan(spinBefore);
  });

  it("transitions cleanly through thinking -> typing (J swap plain dots) -> done (happy eyes)", () => {
    const rig = createThinkingRig("lead", { initialMove: "M1", seed: 11 });
    advanceThinkingRig(rig, 0.4, { rotateMoves: false });
    expect(sampleThinkingFrame(rig).hairOpacity).toBeGreaterThan(0.9);

    setThinkingRigPhase(rig, "typing");
    for (let i = 0; i < 90; i++) advanceThinkingRig(rig, 1 / 60);
    const typingFrame = sampleThinkingFrame(rig);
    expect(typingFrame.scale).toBeCloseTo(0.36, 1);
    expect(typingFrame.hairOpacity).toBe(0);
    expect(typingFrame.leftEye.opacity).toBe(0);
    expect(typingFrame.dot2.visible).toBe(true);
    expect(typingFrame.dot3.visible).toBe(true);
    expect(typingFrame.dot2.r).toBeCloseTo(BOT_DOT_RADIUS, 0);
    expect(typingFrame.dot3.r).toBeCloseTo(BOT_DOT_RADIUS, 0);
    expect(typingFrame.dotSwap).toBeCloseTo(1, 1);

    setThinkingRigPhase(rig, "done");
    for (let i = 0; i < 60; i++) advanceThinkingRig(rig, 1 / 60);
    const doneFrame = sampleThinkingFrame(rig);
    expect(doneFrame.scale).toBeCloseTo(1, 1);
    expect(doneFrame.hairOpacity).toBe(1);
    expect(doneFrame.happyOpacity).toBeCloseTo(1, 1);
    expect(doneFrame.leftEye.opacity).toBe(0);
    expect(doneFrame.dot2.visible).toBe(false);
    expect(doneFrame.dot3.visible).toBe(false);
  });

  it("rotates moves on long waits, starting calm, avoiding repeats, and keeping T2/G2 rare", () => {
    const rng = createSeededRandom(12345);
    for (let i = 0; i < 40; i++) {
      expect(pickInitialThinkingMove("coder", rng).code).not.toBe("T2");
      expect(pickInitialThinkingMove("guard", rng).code).not.toBe("G2");
    }

    const counts: Record<string, number> = { T1: 0, T2: 0, T3: 0, T4: 0 };
    let prev = pickInitialThinkingMove("coder", rng).code;
    for (let i = 0; i < 2000; i++) {
      const next = pickNextThinkingMove("coder", prev, true, rng);
      expect(next.code).not.toBe(prev);
      counts[next.code] = (counts[next.code] ?? 0) + 1;
      prev = next.code;
    }
    expect(counts.T2!).toBeGreaterThan(0);
    expect(counts.T2!).toBeLessThan(counts.T1! * 0.4);
    expect(counts.T2!).toBeLessThan(counts.T3! * 0.4);

    // Ensure rig rotates away from initial move after dwelling past MIN_CALM_DWELL_S when alternateTyping is false.
    const rig = createThinkingRig("lead", { initialMove: "M1", seed: 99 });
    const startCode = rig.move.code;
    for (let i = 0; i < Math.ceil(7.0 / (1 / 60)); i++) advanceThinkingRig(rig, 1 / 60, { alternateTyping: false });
    expect(rig.move.code).not.toBe(startCode);
    expect(rig.rotationsCompleted).toBeGreaterThanOrEqual(1);
  });

  it("exports the shared 1.2s move / 2.4s dots cadence and switches all 18 moves to dots without waiting for full loops", () => {
    expect(THINKING_MOVE_DURATION_S).toBe(1.2);
    expect(THINKING_DOTS_DURATION_S).toBe(2.4);
    expect(THINKING_CADENCE).toEqual({ moveDurationS: 1.2, dotsDurationS: 2.4 });

    for (const move of THINKING_MOVES) {
      const rig = createThinkingRig(move.role, { initialMove: move.code, seed: 21 });
      // At 1.0s every move is still playing its thinking move.
      for (let i = 0; i < 60; i++) advanceThinkingRig(rig, 1 / 60);
      expect(sampleThinkingFrame(rig).visualPhase).toBe("move");

      // Advance past 1.2s (total ~1.25s) and verify every move switches to dots without waiting for move.period.
      for (let i = 0; i < 15; i++) advanceThinkingRig(rig, 1 / 60);
      const afterSwitch = sampleThinkingFrame(rig);
      expect(afterSwitch.phase).toBe("thinking");
      expect(afterSwitch.visualPhase).toBe("dots");

      // Advance ~1.1s further so the J swap settles cleanly into three plain typing dots.
      for (let i = 0; i < 66; i++) advanceThinkingRig(rig, 1 / 60);
      const settled = sampleThinkingFrame(rig);
      expect(settled.visualPhase).toBe("dots");
      expect(settled.scale).toBeCloseTo(0.36, 1);
      expect(settled.hairOpacity).toBe(0);
      expect(settled.leftEye.opacity).toBe(0);
      expect(settled.dot2.visible).toBe(true);
      expect(settled.dot3.visible).toBe(true);
      expect(settled.dot2.r).toBeCloseTo(BOT_DOT_RADIUS, 0);
      expect(settled.dot3.r).toBeCloseTo(BOT_DOT_RADIUS, 0);
    }
  });

  it(
    "keeps the J swap smooth with bounded frame-to-frame deltas on 1.2s alternation, early interrupts, T2, and E3",
    { timeout: 20_000 },
    () => {
      const dt = 1 / 60;
      const assertSmoothTransition = (rig: ReturnType<typeof createThinkingRig>, totalSteps: number) => {
        let prev = sampleThinkingFrame(rig);
        for (let i = 0; i < totalSteps; i++) {
          advanceThinkingRig(rig, dt);
          const cur = sampleThinkingFrame(rig);
          expect(Math.abs(cur.bx - prev.bx)).toBeLessThan(8);
          expect(Math.abs(cur.by - prev.by)).toBeLessThan(10);
          expect(Math.abs(cur.scale - prev.scale)).toBeLessThan(0.12);
          const dRot = cur.rot - prev.rot;
          if (Math.abs(dRot) > 180) {
            expect(Math.abs(Math.abs(dRot) - 360)).toBeLessThan(25);
          } else {
            expect(Math.abs(dRot)).toBeLessThan(35);
          }
          const dBun = cur.bun1X - prev.bun1X;
          if (Math.abs(dBun) > 23) {
            expect(Math.abs(Math.abs(dBun) - 46)).toBeLessThan(6);
          }
          for (const m of [
            rigMatrix(cur),
            hairMatrix(cur),
            eyeMatrix(cur.leftEye),
            eyeMatrix(cur.rightEye),
            dotMatrix(cur.dot2),
            dotMatrix(cur.dot3),
          ]) {
            for (const val of m) expect(Number.isFinite(val)).toBe(true);
            expect(Math.abs(determinant(m))).toBeGreaterThan(1e-7);
          }
          prev = cur;
        }
      };

      for (const move of THINKING_MOVES) {
        // Natural 1.2s alternation transition through J swap and back out.
        assertSmoothTransition(createThinkingRig(move.role, { initialMove: move.code, seed: 31 }), Math.ceil(4.2 / dt));

        // Early composing interrupt at 0.5s mid-move.
        const early = createThinkingRig(move.role, { initialMove: move.code, seed: 37 });
        for (let i = 0; i < 30; i++) advanceThinkingRig(early, dt);
        setThinkingRigPhase(early, "typing");
        assertSmoothTransition(early, Math.ceil(1.5 / dt));
      }

      // Extra T2 mid-somersault interrupt checks at 0.9s, 1.1s, and 1.2s.
      for (const cutS of [0.9, 1.1, 1.2]) {
        const t2 = createThinkingRig("coder", { initialMove: "T2", seed: 7 });
        for (let i = 0; i < Math.round(cutS / dt); i++) advanceThinkingRig(t2, dt);
        setThinkingRigPhase(t2, "typing");
        assertSmoothTransition(t2, Math.ceil(1.2 / dt));
      }

      // E3 floor clip stays active while below floor during automatic 1.2s dots switch, then clears once risen.
      const e3 = createThinkingRig("scout", { initialMove: "E3", seed: 1 });
      for (let i = 0; i < 72; i++) advanceThinkingRig(e3, dt);
      expect(sampleThinkingFrame(e3).clipFloor).toBe(true);
      advanceThinkingRig(e3, dt);
      expect(sampleThinkingFrame(e3).visualPhase).toBe("dots");
      expect(sampleThinkingFrame(e3).clipFloor).toBe(true);
      for (let i = 0; i < 90; i++) advanceThinkingRig(e3, dt);
      expect(sampleThinkingFrame(e3).clipFloor).toBe(false);
    },
  );

  it("switches immediately on early composing, keeps dots continuous when composing arrives during dots, and alternates on long waits", () => {
    const dt = 1 / 60;

    // Early composing interrupt at 0.45s stays in dots past 3.0s without reverting to a move.
    const early = createThinkingRig("lead", { initialMove: "M1", seed: 41 });
    for (let i = 0; i < 27; i++) advanceThinkingRig(early, dt);
    expect(sampleThinkingFrame(early).visualPhase).toBe("move");
    setThinkingRigPhase(early, "typing");
    advanceThinkingRig(early, dt);
    expect(sampleThinkingFrame(early).visualPhase).toBe("dots");
    for (let i = 0; i < 180; i++) advanceThinkingRig(early, dt);
    const earlyLater = sampleThinkingFrame(early);
    expect(earlyLater.phase).toBe("typing");
    expect(earlyLater.visualPhase).toBe("dots");

    // Composing arriving while already in the thinking dots segment keeps hopClock continuous and stays in dots.
    const midDots = createThinkingRig("lead", { initialMove: "M4", seed: 43 });
    for (let i = 0; i < 120; i++) advanceThinkingRig(midDots, dt); // t = 2.0s (inside 1.2s-3.6s dots)
    const before = sampleThinkingFrame(midDots);
    const hopBefore = midDots.hopClock;
    expect(before.visualPhase).toBe("dots");
    setThinkingRigPhase(midDots, "typing");
    advanceThinkingRig(midDots, dt);
    const after = sampleThinkingFrame(midDots);
    expect(midDots.hopClock).toBeGreaterThan(hopBefore);
    expect(Math.abs(after.dot2.cy - before.dot2.cy)).toBeLessThan(4);
    expect(Math.abs(after.dot3.cy - before.dot3.cy)).toBeLessThan(4);
    for (let i = 0; i < 180; i++) advanceThinkingRig(midDots, dt);
    expect(sampleThinkingFrame(midDots).visualPhase).toBe("dots");

    // Long wait alternation: 1.2s move -> 2.4s dots -> 1.2s different move -> 2.4s dots -> 1.2s different move.
    const longRig = createThinkingRig("lead", { initialMove: "M1", seed: 99 });
    const firstMove = longRig.move.code;
    for (let i = 0; i < 66; i++) advanceThinkingRig(longRig, dt); // 1.1s
    expect(sampleThinkingFrame(longRig).visualPhase).toBe("move");
    for (let i = 0; i < 9; i++) advanceThinkingRig(longRig, dt); // 1.25s
    expect(sampleThinkingFrame(longRig).visualPhase).toBe("dots");
    for (let i = 0; i < 138; i++) advanceThinkingRig(longRig, dt); // 3.55s
    expect(sampleThinkingFrame(longRig).visualPhase).toBe("dots");
    for (let i = 0; i < 9; i++) advanceThinkingRig(longRig, dt); // 3.70s
    const secondFrame = sampleThinkingFrame(longRig);
    expect(secondFrame.visualPhase).toBe("move");
    expect(secondFrame.move).not.toBe(firstMove);
    for (let i = 0; i < 63; i++) advanceThinkingRig(longRig, dt); // 4.75s
    expect(sampleThinkingFrame(longRig).visualPhase).toBe("move");
    for (let i = 0; i < 9; i++) advanceThinkingRig(longRig, dt); // 4.90s
    expect(sampleThinkingFrame(longRig).visualPhase).toBe("dots");
    for (let i = 0; i < 138; i++) advanceThinkingRig(longRig, dt); // 7.20s -> may just have switched
    for (let i = 0; i < 9; i++) advanceThinkingRig(longRig, dt); // 7.35s
    const thirdFrame = sampleThinkingFrame(longRig);
    expect(thirdFrame.visualPhase).toBe("move");
    expect(thirdFrame.move).not.toBe(secondFrame.move);
    expect(longRig.rotationsCompleted).toBe(2);

    // Done settle works smoothly from both move and dots.
    const doneFromMove = createThinkingRig("lead", { initialMove: "M1", seed: 5 });
    for (let i = 0; i < 30; i++) advanceThinkingRig(doneFromMove, dt);
    setThinkingRigPhase(doneFromMove, "done");
    for (let i = 0; i < 60; i++) advanceThinkingRig(doneFromMove, dt);
    expect(sampleThinkingFrame(doneFromMove).visualPhase).toBe("done");
    expect(sampleThinkingFrame(doneFromMove).happyOpacity).toBeCloseTo(1, 1);

    const doneFromDots = createThinkingRig("lead", { initialMove: "M1", seed: 5 });
    for (let i = 0; i < 120; i++) advanceThinkingRig(doneFromDots, dt);
    setThinkingRigPhase(doneFromDots, "done");
    for (let i = 0; i < 60; i++) advanceThinkingRig(doneFromDots, dt);
    expect(sampleThinkingFrame(doneFromDots).visualPhase).toBe("done");
    expect(sampleThinkingFrame(doneFromDots).happyOpacity).toBeCloseTo(1, 1);

    // Custom cadence override works cleanly.
    const custom = createThinkingRig("lead", { initialMove: "M1", seed: 13 });
    for (let i = 0; i < 36; i++) advanceThinkingRig(custom, dt, { cadence: { moveDurationS: 0.5, dotsDurationS: 1.0 } });
    expect(sampleThinkingFrame(custom).visualPhase).toBe("dots");
    for (let i = 0; i < 60; i++) advanceThinkingRig(custom, dt, { cadence: { moveDurationS: 0.5, dotsDurationS: 1.0 } });
    expect(sampleThinkingFrame(custom).visualPhase).toBe("move");
  });

  it("provides clean static frames for Reduce Motion", () => {
    for (const role of BOT_CAST_ROLES) {
      const think = staticThinkingFrame(role, "thinking");
      expect(think.scale).toBe(1);
      expect(think.hairOpacity).toBe(1);
      expect(think.leftEye.opacity).toBe(1);
      expect(think.dot2.visible).toBe(false);

      const typing = staticThinkingFrame(role, "typing");
      expect(typing.scale).toBe(0.36);
      expect(typing.hairOpacity).toBe(0);
      expect(typing.leftEye.opacity).toBe(0);
      expect(typing.dot2.visible).toBe(true);
      expect(typing.dot3.visible).toBe(true);
      expect(typing.dot2.r).toBe(BOT_DOT_RADIUS);

      const done = staticThinkingFrame(role, "done");
      expect(done.happyOpacity).toBe(1);
      expect(done.leftEye.opacity).toBe(0);
    }
  });

  it("seeds clock-offset rigs directly into their move pose with zero velocity", () => {
    const t2 = createThinkingRig("coder", { initialMove: "T2", clockOffset: 1.2 });
    const t2Pose = t2.move.pose(t2.clk);
    expect(t2.ch.rot.x).toBeCloseTo(t2Pose.rot!, 6);
    expect(t2.ch.rot.v).toBe(0);
    expect(t2.ch.rot.g).toBeCloseTo(t2Pose.rot!, 6);

    const s2 = createThinkingRig("everyday", { initialMove: "S2", clockOffset: 0.8 });
    const s2Pose = s2.move.pose(s2.clk);
    expect(s2.ch.b1x.x).toBeCloseTo(s2Pose.b1x!, 6);
    expect(s2.ch.b2x.x).toBeCloseTo(s2Pose.b2x!, 6);
    expect(s2.ch.b1x.v).toBe(0);
    expect(s2.ch.b2x.v).toBe(0);
  });
});
