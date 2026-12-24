import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { ChatMsg, DecisionCardBlock } from "@/api";
import {
  formatWaitingSince,
  hasOpenInlineDecision,
  isLegacyRecheckMessage,
  normalizeDecisionOptions,
  shouldShowDecisionQuestion,
} from "./decisionCards";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 1 },
  View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  Pressable: ({ children, testID, disabled }: { children?: ReactNode; testID?: string; disabled?: boolean }) => (
    <button type="button" data-testid={testID} disabled={disabled}>
      {children}
    </button>
  ),
}));
vi.mock("expo-clipboard", () => ({ setStringAsync: vi.fn() }));
vi.mock("expo-haptics", () => ({ impactAsync: vi.fn(), ImpactFeedbackStyle: { Light: "light" } }));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/theme", () => ({
  useTheme: () => ({
    scheme: "dark",
    colors: {
      text: "#F5F2EC",
      textSecondary: "#B2ABA1",
      textTertiary: "#8F887E",
      danger: "#F87171",
    },
    warm: {
      sun: "#FFB84D",
      sunInk: "#1B1712",
      mintBg: "#182320",
      mintLine: "rgba(127,217,174,0.20)",
      mintInk: "#A9E8CB",
      waitingInk: "#FFC872",
    },
  }),
}));
vi.mock("@/ui", () => ({
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
}));
vi.mock("./chatCard", () => ({
  chatInk: () => ({ card: "#1E1C19", card2: "#282522", line: "rgba(255,255,255,0.1)", line2: "rgba(255,255,255,0.18)" }),
}));

const { InlineDecisionCard } = await import("./InlineDecisionCard");

describe("decisionCards helpers", () => {
  it("hides only legacy standalone re-checked messages without structured blocks", () => {
    expect(isLegacyRecheckMessage({ mine: false, text: "Re-checked: still waiting" })).toBe(true);
    expect(isLegacyRecheckMessage({ mine: false, text: "rechecked: nothing changed" })).toBe(true);
    expect(isLegacyRecheckMessage({ mine: true, text: "Re-checked: I checked it" })).toBe(false);
    expect(isLegacyRecheckMessage({ mine: false, text: "Fresh benchmark ready." })).toBe(false);
    expect(
      isLegacyRecheckMessage({
        mine: false,
        text: "Re-checked: pick one",
        blocks: [{ kind: "decision", payload: { question: "Pick one", options: ["A", "B"] } }],
      }),
    ).toBe(false);
  });

  it("formats waiting age as quiet since <date>", () => {
    const now = new Date("2026-12-24T12:00:00Z");
    expect(formatWaitingSince("2026-11-05T11:24:00Z", now)).toBe("since Nov 5");
    expect(formatWaitingSince("2025-11-05T11:24:00Z", now)).toBe("since Nov 5, 2025");
    expect(formatWaitingSince(null, now)).toBeNull();
    expect(formatWaitingSince("not-a-date", now)).toBeNull();
  });

  it("detects open inline decision blocks matching a task", () => {
    const base: ChatMsg = {
      id: 1,
      mine: false,
      text: "Benchmarked both:",
      time: "now",
      at: "2026-11-05T11:24:00Z",
      blocks: [
        {
          kind: "decision",
          payload: { taskId: 12, question: "Pick one", options: ["Pick A", "Pick B"], state: "open" },
        },
      ],
    };
    expect(hasOpenInlineDecision([base], 12)).toBe(true);
    expect(hasOpenInlineDecision([base], 99)).toBe(false);
    expect(
      hasOpenInlineDecision(
        [
          {
            ...base,
            blocks: [{ kind: "decision", payload: { taskId: 12, question: "Pick one", options: ["Pick A"], state: "answered" } }],
          },
        ],
        12,
      ),
    ).toBe(false);
  });

  it("normalizes rich choices and avoids duplicate question text", () => {
    const block: DecisionCardBlock = {
      question: "Benchmarked both on 120k docs:",
      options: ["Pick A", "Pick B"],
      recommend: 0,
      choices: [
        { label: "Pick A", title: "Option A · Managed Search", summary: "$180/mo · zero ops", why: "Ready today" },
        { label: "Pick B", title: "Option B · Self-hosted index", summary: "$45/mo · ~1 day setup" },
      ],
    };
    const normalized = normalizeDecisionOptions(block);
    expect(normalized).toEqual([
      {
        choiceValue: "Pick A",
        title: "Option A · Managed Search",
        subtitle: "$180/mo · zero ops",
        footerNote: "Ready today",
        badge: "Recommended",
        ctaLabel: "Pick A",
        recommended: true,
      },
      {
        choiceValue: "Pick B",
        title: "Option B · Self-hosted index",
        subtitle: "$45/mo · ~1 day setup",
        footerNote: null,
        badge: null,
        ctaLabel: "Pick B",
        recommended: false,
      },
    ]);
    expect(shouldShowDecisionQuestion("Benchmarked both on 120k docs:", "Benchmarked both on 120k docs:")).toBe(false);
    expect(shouldShowDecisionQuestion("Here are the options:", "Which vendor fits best?")).toBe(true);
  });
});

describe("InlineDecisionCard", () => {
  it("renders recommended and neutral option cards when open and chosen state when answered", () => {
    const block: DecisionCardBlock = {
      askId: 50,
      taskId: 12,
      question: "Benchmarked both on 120k docs:",
      options: ["Pick A", "Pick B"],
      recommend: 0,
      choices: [
        { label: "Pick A", title: "Option A · Managed Search", summary: "$180/mo · zero ops", why: "Ready today" },
        { label: "Pick B", title: "Option B · Self-hosted index", summary: "$45/mo · ~1 day setup" },
      ],
      state: "open",
    };
    const openHtml = renderToStaticMarkup(<InlineDecisionCard block={block} messageText={block.question} onPick={vi.fn()} />);
    expect(openHtml).toContain("Option A · Managed Search");
    expect(openHtml).toContain("Recommended");
    expect(openHtml).toContain("Pick A");
    expect(openHtml).toContain("Option B · Self-hosted index");
    expect(openHtml).toContain("Pick B");
    expect(openHtml).toContain("Tap an option or reply below");
    expect(openHtml.match(/Benchmarked both/g)).toBeNull();

    const answeredHtml = renderToStaticMarkup(
      <InlineDecisionCard
        block={{ ...block, state: "answered", answeredChoice: "Pick A" }}
        messageText={block.question}
        onPick={vi.fn()}
      />,
    );
    expect(answeredHtml).toContain("Chosen");
    expect(answeredHtml).not.toContain("Recommended");
    expect(answeredHtml).not.toContain("Tap an option or reply below");
  });
});
