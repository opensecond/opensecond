import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ActivityLoader, ThemeProvider, resolveActivityPalette } from "../index.ts";

afterEach(() => {
  cleanup();
});

describe("ActivityLoader primitive", () => {
  it("renders kinetic starburst glyph and shimmering status text with tabular elapsed clock", () => {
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

    const svg = loader.querySelector("svg");
    expect(svg).not.toBeNull();
    expect(svg).toHaveAttribute("width", "18");
    expect(svg).toHaveAttribute("height", "18");
    expect(loader.querySelector(".animate-spin")).toBeNull();
    expect(loader.querySelector(".animate-pulse")).toBeNull();
    expect(loader.querySelector(".eh-activity-halo")).not.toBeNull();
    expect(loader.querySelector(".eh-activity-star-orbit")).not.toBeNull();
    expect(loader.querySelector(".eh-activity-facet-orbit")).not.toBeNull();
    expect(loader.querySelector(".eh-activity-core")).not.toBeNull();

    const label = screen.getByText("Reading files…");
    expect(label).toHaveAttribute("data-shimmer", "true");
    expect(label).toHaveClass("eh-activity-shimmer");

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
    const svg = loader.querySelector("svg");
    expect(svg).toHaveAttribute("width", "14");
    expect(svg).toHaveAttribute("height", "14");
    expect(loader.querySelector('[data-slot="elapsed"]')).toBeNull();
  });

  it("renders a static glyph and muted text without shimmer when reducedMotion is enabled", () => {
    const { rerender } = render(
      <ThemeProvider initialAppearance="dark" initialReducedMotion={true}>
        <ActivityLoader label="Running checks…" elapsed="1m 05s" />
      </ThemeProvider>,
    );

    let loader = screen.getByTestId("activity-loader");
    expect(loader).toHaveAttribute("data-reduced-motion", "true");
    expect(loader.querySelector(".eh-activity-halo")).toBeNull();
    expect(loader.querySelector(".eh-activity-star-orbit")).toBeNull();
    expect(loader.querySelector(".eh-activity-facet-orbit")).toBeNull();
    expect(loader.querySelector(".eh-activity-core")).toBeNull();
    expect(loader.querySelector(".eh-activity-facet-static")).not.toBeNull();

    let label = screen.getByText("Running checks…");
    expect(label).toHaveAttribute("data-shimmer", "false");
    expect(label).not.toHaveClass("eh-activity-shimmer");

    // Explicit prop override also enforces reduced motion even if ThemeProvider has motion enabled
    rerender(
      <ThemeProvider initialAppearance="dark" initialReducedMotion={false}>
        <ActivityLoader label="Running checks…" reducedMotion={true} />
      </ThemeProvider>,
    );
    loader = screen.getByTestId("activity-loader");
    expect(loader).toHaveAttribute("data-reduced-motion", "true");
    label = screen.getByText("Running checks…");
    expect(label).not.toHaveClass("eh-activity-shimmer");
  });

  it("draws the glyph in the ink, or in a colour it is given", () => {
    expect(resolveActivityPalette().core).toBe("var(--eh-text)");
    expect(resolveActivityPalette("#38BDF8").core).toBe("#38BDF8");

    render(
      <ThemeProvider initialAppearance="dark">
        <ActivityLoader label="Syncing…" />
      </ThemeProvider>,
    );
    const paths = screen.getByTestId("activity-loader").querySelectorAll("path");
    expect(Array.from(paths).some((p) => p.getAttribute("fill") === "var(--eh-text)")).toBe(true);
  });
});
