import { describe, expect, it } from "vitest";
import { HOLD_CONFIRM_MS, holdProgress, holdRemainingLabel, isHoldComplete, shortHoldMessage } from "./holdConfirm";

describe("Tier 3 hold-to-confirm timing and feedback", () => {
  it("enforces a 1.2s hold duration", () => {
    expect(HOLD_CONFIRM_MS).toBe(1200);
  });

  it("clamps hold progress between 0 and 1", () => {
    expect(holdProgress(-50)).toBe(0);
    expect(holdProgress(0)).toBe(0);
    expect(holdProgress(600)).toBe(0.5);
    expect(holdProgress(1200)).toBe(1);
    expect(holdProgress(2000)).toBe(1);
  });

  it("blocks short taps and confirms only once threshold is reached", () => {
    expect(isHoldComplete(0)).toBe(false);
    expect(isHoldComplete(450)).toBe(false);
    expect(isHoldComplete(1199)).toBe(false);
    expect(isHoldComplete(1200)).toBe(true);
    expect(isHoldComplete(1500)).toBe(true);
  });

  it("explains why a short tap was blocked", () => {
    expect(shortHoldMessage(320)).toBe("Held 0.3s — hold for 1.2s to confirm. Single taps are blocked on high-stakes actions.");
  });

  it("counts down what is left of the hold, never below zero", () => {
    expect(holdRemainingLabel(0)).toBe("1.2s");
    expect(holdRemainingLabel(600)).toBe("0.6s");
    expect(holdRemainingLabel(1500)).toBe("0.0s");
    expect(holdRemainingLabel(-100)).toBe("1.2s");
    expect(holdRemainingLabel(250, 2000)).toBe("1.8s");
  });
});
