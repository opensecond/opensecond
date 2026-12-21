import { describe, expect, it, vi } from "vitest";
import { coalesced, followedPollMs, pollMs, refreshAfterMs, retryMs, statePollMs } from "./statePolling";

describe("statePollMs", () => {
  it("backs off while the live stream is connected, and only then", () => {
    expect(statePollMs({ failing: false, following: false })).toBe(pollMs);
    expect(statePollMs({ failing: false, following: true })).toBe(followedPollMs);
    expect(statePollMs({ failing: true, following: true })).toBe(retryMs);
  });

  it("counts from the last answer, so a timer started over by live events still comes round", () => {
    expect(statePollMs({ failing: false, following: true, answeredAgo: 11_000 })).toBe(4_000);
    expect(statePollMs({ failing: false, following: true, answeredAgo: 60_000 })).toBe(retryMs);
    // The phone's clock was set back.
    expect(statePollMs({ failing: false, following: true, answeredAgo: -5_000 })).toBe(followedPollMs);
  });
});

describe("coalesced", () => {
  it("makes one refresh of the events of a turn's end, and another of the next one's", () => {
    vi.useFakeTimers();
    try {
      const refresh = vi.fn();
      const soon = coalesced(refresh);
      soon();
      soon();
      vi.advanceTimersByTime(refreshAfterMs - 1);
      soon();
      expect(refresh).not.toHaveBeenCalled();
      vi.advanceTimersByTime(1);
      expect(refresh).toHaveBeenCalledTimes(1);
      soon();
      vi.advanceTimersByTime(refreshAfterMs);
      expect(refresh).toHaveBeenCalledTimes(2);
    } finally {
      vi.useRealTimers();
    }
  });
});
