import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ActivityLoader, ThemeProvider, resolveActivityPalette } from "../index.ts";

afterEach(() => {
  cleanup();
});

describe("ActivityLoader primitive", () => {
  it("renders quiet 3-dot wave and plain muted label (no shimmer or starburst loops) with tabular elapsed clock", () => {
    render(
      <ThemeProvider initialAppearance="dark" initialReducedMotion={false}>
        <ActivityLoader label="Reading files…" elapsed="14s" />
      </ThemeProvider>,
    );

    const loader = screen.getByTestId("activity-loader");
    expect(loader).toHaveAttribute("role", "status");
    expect(loader).toHaveAttribute("aria-live", "polite");
    expect(loader).toHaveAttribute("data-size", "md");
    expect(loader).toHaveAttribute("data-reduced-motion", "false");

    const dots = loader.querySelectorAll("[data-dot]");
    expect(dots).toHaveLength(3);
    expect(dots[0]).toHaveClass("eh-typing-dot");
    expect(loader.querySelector("svg")).toBeNull();
    expect(loader.querySelector(".animate-spin")).toBeNull();
    expect(loader.querySelector(".eh-activity-halo")).toBeNull();

    const label = screen.getByText("Reading files…");
    expect(label).not.toHaveClass("eh-activity-shimmer");
    expect(label).toHaveClass("text-[var(--eh-text-muted)]");

    const elapsed = screen.getByText("14s");
    expect(elapsed).toHaveClass("tabular-nums");
  });

  it("supports sm size variant and omits elapsed slot when absent", () => {
    render(
      <ThemeProvider initialAppearance="light">
        <ActivityLoader size="sm" label="Thinking…" elapsed={null} />
      </ThemeProvider>,
    );

    const loader = screen.getByTestId("activity-loader");
    expect(loader).toHaveAttribute("data-size", "sm");
    const dots = loader.querySelectorAll("[data-dot]");
    expect(dots[0]).toHaveStyle({ width: "4px", height: "4px" });
    expect(loader.querySelector('[data-slot="elapsed"]')).toBeNull();
  });

  it("renders static stepped dots (0.4/0.7/1.0) without animation when reducedMotion is enabled", () => {
    render(
      <ThemeProvider initialAppearance="dark" initialReducedMotion={true}>
        <ActivityLoader label="Running checks…" elapsed="1m 05s" />
      </ThemeProvider>,
    );

    const loader = screen.getByTestId("activity-loader");
    expect(loader).toHaveAttribute("data-reduced-motion", "true");
    const dots = loader.querySelectorAll("[data-dot]");
    expect(dots).toHaveLength(3);
    expect(dots[0]).not.toHaveClass("eh-typing-dot");
    expect(dots[0]).toHaveStyle({ opacity: "0.4" });
    expect(dots[1]).toHaveStyle({ opacity: "0.7" });
    expect(dots[2]).toHaveStyle({ opacity: "1" });
  });

  it("resolves palette cleanly with default muted ink or explicit override", () => {
    expect(resolveActivityPalette().core).toBe("var(--eh-text-muted)");
    expect(resolveActivityPalette("#38BDF8").core).toBe("#38BDF8");
  });
});
