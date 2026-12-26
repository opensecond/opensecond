import { createRequire } from "node:module";
import React, { type ReactElement, type ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { QueuedMessage } from "@/api";
import { UserBubble } from "./Bubbles";
import { QueuedTray, editChanges, queuedDraft } from "./QueuedTray";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

vi.mock("expo-clipboard", () => ({ setStringAsync: vi.fn(async () => undefined) }));
vi.mock("expo-haptics", () => ({ impactAsync: vi.fn(async () => undefined), ImpactFeedbackStyle: { Light: "Light" } }));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  Image: () => null,
  ScrollView: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  Pressable: ({ children, testID, accessibilityLabel }: { children?: ReactNode; testID?: string; accessibilityLabel?: string }) => (
    <button type="button" data-testid={testID} aria-label={accessibilityLabel}>
      {children}
    </button>
  ),
  StyleSheet: { hairlineWidth: 1, absoluteFill: {}, create: <T extends Record<string, unknown>>(styles: T) => styles },
  TextInput: ({ value }: { value?: string }) => <textarea defaultValue={value} />,
  View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
}));
vi.mock("react-native-reanimated", () => ({
  default: { View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div> },
  View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  FadeIn: { duration: () => undefined },
  FadeOut: { duration: () => undefined },
  LinearTransition: { duration: () => undefined },
  useReducedMotion: () => false,
}));
vi.mock("@/theme", () => ({
  monoFont: "monospace",
  MOTION: { fast: 140, base: 180 },
  useTheme: () => ({
    scheme: "dark" as const,
    chatStyle: "open" as const,
    colors: new Proxy({}, { get: () => "#888888" }),
    radius: { xs: 4, sm: 8, md: 12, lg: 16, pill: 999 },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16 },
    type: { body: { fontSize: 16 }, callout: { fontSize: 15 }, footnote: { fontSize: 13 }, caption: { fontSize: 12 } },
  }),
}));
vi.mock("@/ui", () => ({
  Face: () => null,
  Icon: ({ name }: { name: string }) => <span data-icon={name} />,
  Markdown: ({ text }: { text: string }) => <div>{text}</div>,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
}));
vi.mock("./AnchorThreadLine", () => ({ AnchorThreadLine: () => null }));
vi.mock("./Attachments", () => ({ Attachments: () => null }));
vi.mock("./TraceRow", () => ({ TraceRow: () => null }));
vi.mock("./RefChips", () => ({ RefChips: () => null }));
vi.mock("./ThreadUpdateRow", () => ({ ThreadUpdateRow: () => null }));
vi.mock("@/features/files/ServerImage", () => ({ ServerImage: () => null }));

const long = `Also: ${"check every step of the launch plan. ".repeat(6)}`.trim();
const item: QueuedMessage = { id: 7, text: "Also: check every step…", fullText: long, at: "2026-12-10T08:00:00Z" };

describe("queued tray", () => {
  it("offers Edit beside Run now and remove on each queued row", () => {
    const html = renderToStaticMarkup(
      <QueuedTray items={[item]} onRunNow={vi.fn()} onCancel={vi.fn()} onEdit={vi.fn(async () => undefined)} />,
    );
    expect(html).toContain('aria-label="Edit queued message: Also: check every step…"');
    expect(html).toContain('aria-label="Run queued message now: Also: check every step…"');
    expect(html).toContain('aria-label="Remove queued message: Also: check every step…"');
    expect(html).toContain('data-icon="pencil"');
    expect(html).not.toContain("<textarea");
  });

  it("edits from the whole text, never the cut preview, and sends only a change", () => {
    expect(queuedDraft(item)).toBe(long);
    expect(queuedDraft({ id: 8, text: "older server", at: item.at })).toBe("older server");
    expect(editChanges(item, long)).toBe(false);
    expect(editChanges(item, "Ship on Thursday instead")).toBe(true);
  });

  it("never marks a chat bubble as queued: queued messages live in the tray only", () => {
    const html = renderToStaticMarkup(<UserBubble text="Ship on Friday" onLink={vi.fn()} />);
    expect(html).not.toContain("Queued");
  });
});
