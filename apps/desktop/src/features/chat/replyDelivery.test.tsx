import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider } from "@/design-system/index.ts";
import { createLiveStore } from "@/state/liveStore.ts";
import { TurnOutcomeRow, WorkingGroupRow } from "./WorkingGroupRow.tsx";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const maya = { id: "maya", name: "Maya" };
const designer = { id: "designer", name: "Designer" };

describe("P0.2 WhatsApp-style Reply Delivery (Desktop)", () => {
  it("debounces typing bubble for 150ms on brand-new turns, shows plain tool hint after >3s, and >20s cue", () => {
    vi.useFakeTimers();
    const base = new Date("2026-12-23T14:00:00.000Z");
    vi.setSystemTime(base);

    render(
      <ThemeProvider initialReducedMotion={false}>
        <WorkingGroupRow
          turns={[
            {
              agent: maya,
              live: {
                turn: 1,
                doing: "Checking Toronto venue quotes",
                text: "Buffering reply for New York offsite",
                startedAt: base.toISOString(),
                plan: [
                  { id: "p1", title: "Shortlist venues", status: "done" },
                  { id: "p2", title: "Compare USD pricing", status: "in_progress" },
                ],
              },
            },
          ]}
        />
      </ThemeProvider>,
    );

    // 0ms: debounced away to avoid flicker on instant acks.
    expect(screen.queryByTestId("working-group")).not.toBeInTheDocument();

    act(() => {
      vi.advanceTimersByTime(160);
    });
    expect(screen.getByTestId("working-group-label")).toHaveTextContent("Maya is typing…");
    expect(screen.queryByTestId("working-group-hint")).not.toBeInTheDocument();
    expect(screen.queryByTestId("working-group-long-cue")).not.toBeInTheDocument();
    expect(screen.queryByTestId("streaming-bubble")).not.toBeInTheDocument();

    act(() => {
      vi.advanceTimersByTime(3_000);
    });
    const hint = screen.getByTestId("working-group-hint");
    expect(hint).toHaveTextContent("checking Toronto venue quotes…");
    expect(hint).not.toHaveClass("eh-phase-shimmer");

    act(() => {
      vi.advanceTimersByTime(17_500);
    });
    expect(screen.getByTestId("working-group-long-cue")).toHaveTextContent("Working in background — safe to leave");
    expect(screen.getByTestId("working-group-steps")).toHaveTextContent("View 1/2 steps");
  });

  it("renders Stopped (with Show partial draft toggle when >40 chars) and Error/Timeout with Retry", () => {
    const store = createLiveStore();
    store.getState().set(1, {
      turn: 7,
      agentId: "maya",
      agentName: "Maya",
      doing: "Drafting",
      text: "Here are two quiet New York lofts under $4,500 USD for Jan 22.",
    });
    store.getState().endTurn(1, 7, "maya", "stopped");
    const stopped = store.getState().lastOutcomeByRoom[1]!;
    expect(stopped.kind).toBe("stopped");

    const { rerender } = render(
      <ThemeProvider initialReducedMotion={true}>
        <TurnOutcomeRow outcome={stopped} />
      </ThemeProvider>,
    );
    expect(screen.getByTestId("turn-outcome-stopped")).toHaveTextContent("Stopped by you");
    fireEvent.click(screen.getByTestId("toggle-partial-draft"));
    expect(screen.getByTestId("partial-draft-content")).toHaveTextContent("New York lofts under $4,500 USD");

    const onRetry = vi.fn();
    store.getState().set(1, { turn: 8, agentId: designer.id, agentName: designer.name, doing: "Working", text: "" });
    store.getState().endTurn(1, 8, designer.id, "timeout");
    const failed = store.getState().lastOutcomeByRoom[1]!;
    rerender(
      <ThemeProvider initialReducedMotion={true}>
        <TurnOutcomeRow outcome={failed} onRetry={onRetry} />
      </ThemeProvider>,
    );
    expect(screen.getByTestId("turn-outcome-failed")).toHaveTextContent("Designer couldn't finish");
    expect(screen.getByTestId("turn-outcome-failed")).toHaveTextContent("request timed out");
    fireEvent.click(screen.getByTestId("turn-outcome-retry"));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });
});
