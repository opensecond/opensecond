import fs from "node:fs";
import path from "node:path";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import * as DesignSystem from "../index.ts";
import { TEAMMATE_CAST, TEAMMATE_ROLES } from "../theme/cast.ts";
import { TEAMMATE_STATES, TeammateAvatar } from "./TeammateAvatar.tsx";

afterEach(cleanup);

const COLOURS = {
  lead: "#FFB84D",
  coder: "#7CC4F8",
  scout: "#B9A7F8",
  everyday: "#FF8D7A",
  guard: "#7FD9AE",
} as const;

describe("TeammateAvatar", () => {
  it("is exported from the design system with its cast", () => {
    expect(DesignSystem.TeammateAvatar).toBe(TeammateAvatar);
    expect(DesignSystem.TEAMMATE_ROLES).toEqual(["lead", "coder", "scout", "everyday", "guard"]);
  });

  for (const role of TEAMMATE_ROLES) {
    it(`draws ${role} as one disc in its own colour with its crescents behind it`, () => {
      render(<TeammateAvatar role={role} data-testid="mate" />);
      const mate = screen.getByTestId("mate");
      expect(mate).toHaveAttribute("data-role", role);
      expect(mate).toHaveAccessibleName(`${TEAMMATE_CAST[role].label}, here`);
      const disc = mate.querySelector("circle[r='35']");
      expect(disc).toHaveAttribute("fill", COLOURS[role]);
      // Each crescent part plus the soft inner one, all in the role's deep colour.
      const crescents = mate.querySelectorAll(`path[fill='${TEAMMATE_CAST[role].deep}']`);
      expect(crescents).toHaveLength(TEAMMATE_CAST[role].parts.length + 1);
    });
  }

  it("shows each live state on the face and in its name", () => {
    const parts: Record<(typeof TEAMMATE_STATES)[number], { show: string[]; hide: string[]; words: string }> = {
      idle: { show: ["eyes-open"], hide: ["thinking", "waiting", "eyes-happy", "eyes-shut", "sleep"], words: "here" },
      working: { show: ["eyes-open", "thinking"], hide: ["waiting", "eyes-happy", "sleep"], words: "working" },
      waiting: { show: ["eyes-open", "waiting"], hide: ["thinking", "eyes-happy", "sleep"], words: "waiting for you" },
      happy: { show: ["eyes-happy"], hide: ["eyes-open", "thinking", "waiting", "sleep"], words: "done" },
      resting: { show: ["eyes-shut", "sleep"], hide: ["eyes-open", "thinking", "waiting"], words: "resting" },
    };
    for (const state of TEAMMATE_STATES) {
      const { unmount } = render(<TeammateAvatar role="coder" name="Product Friend" state={state} data-testid="mate" />);
      const mate = screen.getByTestId("mate");
      expect(mate).toHaveAttribute("data-state", state);
      expect(mate).toHaveAccessibleName(`Product Friend, ${parts[state].words}`);
      for (const part of parts[state].show) expect(mate.querySelector(`[data-part='${part}']`), `${state} ${part}`).not.toBeNull();
      for (const part of parts[state].hide) expect(mate.querySelector(`[data-part='${part}']`), `${state} ${part}`).toBeNull();
      unmount();
    }
  });

  it("marks waiting with the sun, the one colour that means it needs you", () => {
    render(<TeammateAvatar role="guard" state="waiting" data-testid="mate" />);
    const dot = screen.getByTestId("mate").querySelector("[data-part='waiting'] circle");
    expect(dot?.getAttribute("style")).toContain("var(--eh-sun");
  });

  it("holds still on request and keeps its size in the 128:110 drawing", () => {
    render(<TeammateAvatar role="scout" state="working" size={48} reducedMotion data-testid="mate" />);
    const mate = screen.getByTestId("mate");
    expect(mate).toHaveAttribute("data-still", "true");
    expect(mate.style.width).toBe("48px");
    expect(mate.querySelector("svg")).toHaveAttribute("viewBox", "-64 -72 128 110");
  });

  it("moves only through the stylesheet, which stops it under reduced motion", () => {
    render(<TeammateAvatar data-testid="mate" />);
    const mate = screen.getByTestId("mate");
    expect(mate).toHaveClass("eh-teammate");
    expect(mate).not.toHaveAttribute("data-still");
    expect(mate.querySelector("[style*='animation']")).toBeNull();
    const css = fs.readFileSync(path.resolve(import.meta.dirname, "../theme/tokens.css"), "utf8");
    expect(css).toMatch(/\.eh-teammate\[data-still="true"\] \*\s*\{\s*animation: none !important;/);
    // The global reduced-motion rules (the system setting and the app's own) stop every animation, the cast's too.
    expect(css).toMatch(
      /@media \(prefers-reduced-motion: reduce\)\s*\{\s*\*,\s*\*::before,\s*\*::after\s*\{[^}]*animation: none !important;/,
    );
    expect(css).toMatch(/:root\[data-reduced-motion="true"\] \*,/);
  });

  it("can be decoration when its name is written beside it", () => {
    render(<TeammateAvatar decorative data-testid="mate" />);
    const mate = screen.getByTestId("mate");
    expect(mate).toHaveAttribute("aria-hidden", "true");
    expect(mate).not.toHaveAttribute("role");
    expect(screen.queryByRole("img")).toBeNull();
  });
});
