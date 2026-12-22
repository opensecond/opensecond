import { act, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ToastProvider, useToast } from "./Toast.tsx";

function PushButton() {
  const { pushToast } = useToast();
  return (
    <button type="button" onClick={() => pushToast({ title: "Saved", durationMs: 4200 })}>
      Push
    </button>
  );
}

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("ToastProvider", () => {
  it("clears pending auto-dismiss timers on unmount", () => {
    vi.useFakeTimers();
    const clearSpy = vi.spyOn(globalThis, "clearTimeout");

    const { unmount } = render(
      <ToastProvider>
        <PushButton />
      </ToastProvider>,
    );

    act(() => {
      screen.getByRole("button", { name: "Push" }).click();
    });
    expect(screen.getByText("Saved")).toBeInTheDocument();
    expect(vi.getTimerCount()).toBe(1);

    unmount();
    expect(clearSpy).toHaveBeenCalledTimes(1);
    expect(vi.getTimerCount()).toBe(0);

    act(() => {
      vi.advanceTimersByTime(5000);
    });
  });
});
