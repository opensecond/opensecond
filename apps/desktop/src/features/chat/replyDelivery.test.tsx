import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider } from "@/design-system/index.ts";
import { enableAgentsPluginForTest } from "@/plugins/agents/enableAgentsForTest.ts";
import { resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { createLiveStore } from "@/state/liveStore.ts";
import { TurnOutcomeRow, WorkingGroupRow } from "./WorkingGroupRow.tsx";

beforeEach(async () => {
  await enableAgentsPluginForTest();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  resetDesktopKernelForTests();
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
    expect(screen.queryByTestId("waiting-pill-trigger")).not.toBeInTheDocument();
    expect(screen.queryByTestId("waiting-shimmer-pill")).not.toBeInTheDocument();
    expect(screen.getByTestId("waiting-bot-maya")).toHaveAttribute("data-phase", "typing");
    expect(screen.getByTestId("waiting-bot-maya").querySelector("svg")).toHaveAttribute("viewBox", "-52 -61 104 104");
    expect(screen.queryByTestId("working-group-hint")).not.toBeInTheDocument();
    expect(screen.queryByTestId("working-group-long-cue")).not.toBeInTheDocument();
    expect(screen.queryByTestId("working-group-steps")).not.toBeInTheDocument();
    expect(screen.queryByTestId("working-group-drawer")).not.toBeInTheDocument();
    expect(screen.getByTestId("working-group")).not.toHaveTextContent("fact_set.json");

    // Tap waiting character opens Thinking sheet with strictly plain server thinkingSteps.
    fireEvent.click(screen.getByTestId("waiting-char-trigger"));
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
    expect(screen.getByTestId("waiting-bot-maya")).toHaveAttribute("data-phase", "done");
    expect(screen.getByTestId("waiting-bot-maya").querySelector("path[data-part='eyes-happy']")).not.toBeNull();
    act(() => {
      vi.advanceTimersByTime(700);
    });
    expect(screen.queryByTestId("working-group")).not.toBeInTheDocument();
  });

  it("switches between thinking and J-swap typing dots, respects Reduce Motion, and pauses off screen", () => {
    const rafSpy = vi.spyOn(window, "requestAnimationFrame").mockImplementation(() => 7);
    const cafSpy = vi.spyOn(window, "cancelAnimationFrame").mockImplementation(() => undefined);

    let ioCallback: ((entries: IntersectionObserverEntry[]) => void) | null = null;
    const origIo = globalThis.IntersectionObserver;
    class MockIntersectionObserver {
      constructor(cb: (entries: IntersectionObserverEntry[]) => void) {
        ioCallback = cb;
      }
      observe() {}
      disconnect() {}
    }
    globalThis.IntersectionObserver = MockIntersectionObserver as unknown as typeof IntersectionObserver;

    try {
      const thinkingTurn = [
        {
          agent: maya,
          typingState: "thinking" as const,
          live: { turn: 1, doing: "Thinking", text: "" },
        },
      ];
      const { rerender, unmount } = render(
        <ThemeProvider initialReducedMotion={false}>
          <WorkingGroupRow turns={thinkingTurn} />
        </ThemeProvider>,
      );

      expect(screen.getByTestId("waiting-bot-maya")).toHaveAttribute("data-phase", "thinking");
      expect(rafSpy).toHaveBeenCalled();

      // Leaving viewport pauses animation.
      act(() => {
        ioCallback?.([{ isIntersecting: false } as IntersectionObserverEntry]);
      });
      expect(screen.getByTestId("waiting-bot-maya")).toHaveAttribute("data-paused", "true");
      expect(cafSpy).toHaveBeenCalled();

      // Returning to viewport resumes animation; composing triggers J-swap typing dots.
      act(() => {
        ioCallback?.([{ isIntersecting: true } as IntersectionObserverEntry]);
      });
      expect(screen.getByTestId("waiting-bot-maya")).not.toHaveAttribute("data-paused");

      rerender(
        <ThemeProvider initialReducedMotion={false}>
          <WorkingGroupRow turns={[{ ...thinkingTurn[0]!, typingState: "composing" }]} />
        </ThemeProvider>,
      );
      expect(screen.getByTestId("waiting-bot-maya")).toHaveAttribute("data-phase", "typing");

      // Document visibility hidden also pauses animation.
      Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true });
      act(() => {
        document.dispatchEvent(new Event("visibilitychange"));
      });
      expect(screen.getByTestId("waiting-bot-maya")).toHaveAttribute("data-paused", "true");
      Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });

      // Reduce Motion renders still simple 3 plain dots with zero RAF loops.
      unmount();
      rafSpy.mockClear();
      const reducedView = render(
        <ThemeProvider initialReducedMotion={true}>
          <WorkingGroupRow turns={[{ ...thinkingTurn[0]!, typingState: "composing" }]} />
        </ThemeProvider>,
      );
      const reducedBot = screen.getByTestId("waiting-bot-maya");
      expect(reducedBot).toHaveAttribute("data-reduced-motion", "true");
      expect(reducedBot).toHaveAttribute("data-paused", "true");
      expect(reducedBot.querySelectorAll("circle[data-part='typing-dot']")).toHaveLength(2);
      expect(rafSpy).not.toHaveBeenCalled();
      reducedView.unmount();
    } finally {
      globalThis.IntersectionObserver = origIo;
      rafSpy.mockRestore();
      cafSpy.mockRestore();
    }
  });

  it("alternates thinking move -> J-swap dots at 1.2s -> next move after 2.4s dots, switches immediately on composing, and keeps Reduce Motion static", () => {
    const callbacks = new Map<number, FrameRequestCallback>();
    let nextId = 1;
    const rafSpy = vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      const id = nextId++;
      callbacks.set(id, cb);
      return id;
    });
    const cafSpy = vi.spyOn(window, "cancelAnimationFrame").mockImplementation((id) => {
      callbacks.delete(id);
    });

    let tsMs = 0;
    const stepMs = (deltaMs: number) => {
      const steps = Math.max(1, Math.round(deltaMs / (1000 / 60)));
      const perStep = deltaMs / steps;
      act(() => {
        for (let i = 0; i < steps; i++) {
          tsMs += perStep;
          const pending = [...callbacks.values()];
          callbacks.clear();
          for (const cb of pending) cb(tsMs);
        }
      });
    };

    try {
      const thinkingTurn = [
        {
          agent: maya,
          typingState: "thinking" as const,
          live: { turn: 1, doing: "Thinking", text: "" },
        },
      ];
      const { rerender, unmount } = render(
        <ThemeProvider initialReducedMotion={false}>
          <WorkingGroupRow turns={thinkingTurn} />
        </ThemeProvider>,
      );

      const bot = screen.getByTestId("waiting-bot-maya");
      // Initial frame establishes RAF baseline at ts = 0.
      act(() => {
        const pending = [...callbacks.values()];
        callbacks.clear();
        for (const cb of pending) cb(0);
      });
      const initialMove = bot.getAttribute("data-move");
      expect(bot).toHaveAttribute("data-phase", "thinking");
      expect(bot).toHaveAttribute("data-visual-phase", "move");

      // After 1.25s it switches automatically to J-swap dots without waiting for the move loop to finish.
      stepMs(1250);
      expect(bot).toHaveAttribute("data-phase", "thinking");
      expect(bot).toHaveAttribute("data-visual-phase", "dots");
      stepMs(400);
      const dots = bot.querySelectorAll("circle[data-part='typing-dot']");
      expect(dots).toHaveLength(2);
      expect(Number(dots[0]!.getAttribute("r"))).toBeGreaterThan(0);

      // Total ~3.7s (1.2s move + 2.4s dots) rotates back to a different thinking move.
      stepMs(2050);
      expect(bot).toHaveAttribute("data-phase", "thinking");
      expect(bot).toHaveAttribute("data-visual-phase", "move");
      expect(bot.getAttribute("data-move")).not.toBe(initialMove);

      // Composing at 0.4s mid-move switches immediately to typing dots.
      stepMs(400);
      expect(bot).toHaveAttribute("data-visual-phase", "move");
      rerender(
        <ThemeProvider initialReducedMotion={false}>
          <WorkingGroupRow turns={[{ ...thinkingTurn[0]!, typingState: "composing" }]} />
        </ThemeProvider>,
      );
      expect(bot).toHaveAttribute("data-phase", "typing");
      expect(bot).toHaveAttribute("data-visual-phase", "dots");

      unmount();
      callbacks.clear();
      rafSpy.mockClear();

      const reduced = render(
        <ThemeProvider initialReducedMotion={true}>
          <WorkingGroupRow turns={thinkingTurn} />
        </ThemeProvider>,
      );
      expect(screen.getByTestId("waiting-bot-maya")).toHaveAttribute("data-visual-phase", "move");
      expect(rafSpy).not.toHaveBeenCalled();
      reduced.unmount();
    } finally {
      rafSpy.mockRestore();
      cafSpy.mockRestore();
    }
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
