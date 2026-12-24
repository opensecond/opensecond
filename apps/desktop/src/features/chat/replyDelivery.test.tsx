import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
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

describe("Calm Hair Bot waiting row & Thinking sheet (Desktop)", () => {
  it("debounces for 150ms, strips legacy waiting noise, opens Liquid Glass Thinking sheet on click, and settles happy", () => {
    vi.useFakeTimers();
    const base = new Date("2026-12-23T14:00:00.000Z");
    vi.setSystemTime(base);

    const turns = [
      {
        agent: maya,
        live: {
          turn: 1,
          doing: "reading fact_set.json",
          thinking: "Raw trace inspecting fact_set.json",
          steps: [{ id: "raw1", kind: "tool" as const, label: "reading fact_set.json", status: "running" as const }],
          text: "Buffering reply for New York offsite",
          startedAt: base.toISOString(),
          thinkingSteps: [
            { id: "p1", label: "Shortlisted venues", state: "done" as const },
            { id: "p2", label: "Comparing venue hold windows", state: "doing" as const },
            { id: "p3", label: "Preparing summary", state: "todo" as const },
          ],
        },
      },
    ];

    const { rerender } = render(
      <ThemeProvider initialReducedMotion={false}>
        <WorkingGroupRow turns={turns} handedOffId={null} />
      </ThemeProvider>,
    );

    // 0ms: debounced away to avoid flicker on instant acks.
    expect(screen.queryByTestId("working-group")).not.toBeInTheDocument();

    act(() => {
      vi.advanceTimersByTime(160);
    });
    expect(screen.getByTestId("waiting-char-trigger")).toBeInTheDocument();
    expect(screen.getByTestId("waiting-pill-trigger")).toBeInTheDocument();
    expect(screen.getByTestId("waiting-shimmer-pill")).toHaveTextContent("");
    expect(screen.getByTestId("waiting-bot-maya").querySelector("svg")).toHaveAttribute("viewBox", "-52 -61 104 104");
    expect(screen.queryByTestId("working-group-hint")).not.toBeInTheDocument();
    expect(screen.queryByTestId("working-group-long-cue")).not.toBeInTheDocument();
    expect(screen.queryByTestId("working-group-steps")).not.toBeInTheDocument();
    expect(screen.queryByTestId("working-group-drawer")).not.toBeInTheDocument();
    expect(screen.getByTestId("working-group")).not.toHaveTextContent("fact_set.json");

    // Tap shimmer pill opens Thinking sheet with strictly plain server thinkingSteps.
    fireEvent.click(screen.getByTestId("waiting-pill-trigger"));
    const sheet = within(screen.getByTestId("thinking-sheet"));
    expect(sheet.getByRole("heading", { name: "Thinking" })).toBeInTheDocument();
    expect(sheet.getByText("Shortlisted venues")).toBeInTheDocument();
    expect(sheet.getByText("Comparing venue hold windows")).toBeInTheDocument();
    expect(sheet.getByText("Preparing summary")).toBeInTheDocument();
    expect(screen.getByTestId("thinking-sheet")).not.toHaveTextContent("fact_set.json");
    expect(screen.getByTestId("thinking-sheet")).not.toHaveTextContent("Raw trace");

    // Escape closes Thinking sheet.
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByTestId("thinking-sheet")).not.toBeInTheDocument();

    // Handoff switches to happy ^ ^ eyes during settle before unmount.
    rerender(
      <ThemeProvider initialReducedMotion={false}>
        <WorkingGroupRow turns={[]} handedOffId={42} />
      </ThemeProvider>,
    );
    expect(screen.getByTestId("waiting-bot-maya").querySelector("path[data-part='eyes-happy']")).not.toBeNull();
    act(() => {
      vi.advanceTimersByTime(560);
    });
    expect(screen.queryByTestId("working-group")).not.toBeInTheDocument();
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
