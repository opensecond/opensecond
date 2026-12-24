import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AgentMentionChip, MENTION_CHIP_PALETTE, ThemeProvider, initialsOf } from "../index.ts";

afterEach(() => {
  cleanup();
});

describe("AgentMentionChip", () => {
  it("exposes WCAG AA Light & Dark accent tint tokens for every cast role and human monogram", () => {
    const roles = ["lead", "coder", "scout", "everyday", "guard", "human"] as const;
    for (const role of roles) {
      expect(MENTION_CHIP_PALETTE[role].light.ink).toMatch(/^#[0-9A-F]{6}$/i);
      expect(MENTION_CHIP_PALETTE[role].dark.ink).toMatch(/^#[0-9A-F]{6}$/i);
      expect(MENTION_CHIP_PALETTE[role].light.fill).toBeTruthy();
      expect(MENTION_CHIP_PALETTE[role].dark.fill).toBeTruthy();
    }
    expect(initialsOf("Alex Chen")).toBe("AC");
    expect(initialsOf("Maya")).toBe("MA");
  });

  it("renders inline, composer (with × clear), and header sizes without redundant @ icon", () => {
    const onRemove = vi.fn();
    render(
      <ThemeProvider initialAppearance="light">
        <AgentMentionChip name="Designer" role="scout" size="inline" onUserBubble data-testid="chip-inline" />
        <AgentMentionChip name="Maya" role="everyday" size="composer" selected onRemove={onRemove} data-testid="chip-composer" />
        <AgentMentionChip name="Alex Chen" role="human" size="header" presence="waiting" data-testid="chip-header" />
      </ThemeProvider>,
    );

    expect(screen.getByTestId("chip-inline")).toHaveAttribute("data-size", "inline");
    expect(screen.getByTestId("chip-inline")).toHaveTextContent("@Designer");

    const composerChip = screen.getByTestId("chip-composer");
    expect(composerChip).toHaveAttribute("data-size", "composer");
    expect(composerChip).toHaveAttribute("data-selected", "true");
    fireEvent.click(screen.getByLabelText("Remove @Maya"));
    expect(onRemove).toHaveBeenCalledTimes(1);

    const headerChip = screen.getByTestId("chip-header");
    expect(headerChip).toHaveAttribute("data-role", "human");
    expect(headerChip).toHaveAttribute("data-presence", "waiting");
    expect(headerChip).toHaveTextContent("AC");
    expect(headerChip).toHaveTextContent("@Alex Chen");
  });

  it("renders presence dots and accessible labels for Online, Busy, and Waiting states", () => {
    const onClick = vi.fn();
    render(
      <ThemeProvider initialAppearance="dark">
        <AgentMentionChip name="Coder" role="coder" presence="busy" onClick={onClick} data-testid="chip-busy" />
        <AgentMentionChip name="Guard" role="guard" presence="online" data-testid="chip-online" />
      </ThemeProvider>,
    );

    const busy = screen.getByTestId("chip-busy");
    expect(busy).toHaveAttribute("aria-label", "Open Coder profile, busy");
    expect(busy.querySelector('[data-slot="mention-presence"]')).toHaveAttribute("data-presence", "busy");
    fireEvent.click(busy);
    expect(onClick).toHaveBeenCalledTimes(1);

    const online = screen.getByTestId("chip-online");
    expect(online).toHaveAttribute("aria-label", "Guard, online");
    expect(online.querySelector('[data-slot="mention-presence"]')).toHaveAttribute("data-presence", "online");
  });
});
