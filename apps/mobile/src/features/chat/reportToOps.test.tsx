import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { ChatMsg, IncidentReportBlock, OpsReportReceiptBlock } from "@/api";
import { AssistantBubble, UserBubble } from "./Bubbles";
import { collectMobileOpsTelemetry, getIncidentReportBlock, getOpsReportReceiptBlock, hasIncidentReportBlock } from "./opsTelemetry";
import { ReportToOpsSheet } from "./ReportToOpsSheet";
import { buildRows } from "./rows";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

vi.mock("expo-constants", () => ({ default: { expoConfig: { version: "0.1.0" } } }));
vi.mock("@/services", () => ({
  api: {
    ops: {
      preview: vi.fn(),
      createReport: vi.fn(),
      updateStatus: vi.fn(),
    },
  },
}));
vi.mock("@/theme", () => ({
  monoFont: "monospace",
  MOTION: { instant: 90, fast: 140, base: 180, settle: 210, sheet: 260, ambientTyping: 1200, ambientBreathe: 2400 },
  SPRING_PRESS: { damping: 24, stiffness: 420, mass: 0.7 },
  useTheme: () => ({
    scheme: "light",
    colors: {
      text: "#111111",
      textSecondary: "#666666",
      textTertiary: "#999999",
      accent: "#E0501E",
      accentSoft: "#FDECE6",
      background: "#FFFFFF",
      surface: "#FFFFFF",
      surfaceRaised: "#F5F5F5",
      border: "#DDDDDD",
      done: "#1E7F4F",
      needsYou: "#9A5B00",
      onBubbleMine: "#111111",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 },
    radius: { sm: 8, md: 12, lg: 16, bubble: 22, pill: 999 },
    warm: { userBubble: "#EEE8DD" },
  }),
}));
vi.mock("react-native", () => ({
  Linking: { openURL: vi.fn(async () => undefined) },
  Platform: { OS: "ios" },
  StyleSheet: { hairlineWidth: 1, create: <T,>(s: T) => s },
  View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  ScrollView: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  Pressable: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  Switch: ({ testID, value }: { testID?: string; value?: boolean }) => (
    <input data-testid={testID} type="checkbox" readOnly checked={Boolean(value)} />
  ),
  TextInput: ({ placeholder }: { placeholder?: string }) => <input placeholder={placeholder} readOnly />,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
}));
vi.mock("react-native-reanimated", () => ({
  useReducedMotion: () => false,
}));
vi.mock("@/ui", () => ({
  Button: ({ label }: { label: string }) => <button type="button">{label}</button>,
  Face: () => <span />,
  Icon: ({ name }: { name: string }) => <span>{name}</span>,
  Markdown: ({ text }: { text: string }) => <span>{text}</span>,
  Sheet: ({ title, children, footer }: { title: string; children: ReactNode; footer?: ReactNode }) => (
    <div data-testid="sheet">
      <span>{title}</span>
      {children}
      {footer}
    </div>
  ),
  TeammateAvatar: () => <span />,
  Text: ({ children, testID }: { children?: ReactNode; testID?: string }) => <span data-testid={testID}>{children}</span>,
}));
vi.mock("@/ui/markdownParse", () => ({
  buildMarkdownCacheKey: (id?: number) => String(id ?? ""),
  getCachedBlocks: () => [],
}));
vi.mock("@/features/agents/spaceTeammates", () => ({ avatarTileBg: () => "#EEEEEE" }));
vi.mock("@/features/files/ServerImage", () => ({ ServerImage: () => null }));
vi.mock("./AnchorThreadLine", () => ({ AnchorThreadLine: () => null }));
vi.mock("./Attachments", () => ({ Attachments: () => null }));
vi.mock("./DelegationGroupCard", () => ({ DelegationGroupCard: () => null }));
vi.mock("./InlineDecisionCard", () => ({ InlineDecisionCard: () => null }));
vi.mock("./QuoteView", () => ({ QuoteView: () => null }));
vi.mock("./RefChips", () => ({ RefChips: () => null }));
vi.mock("./TraceRow", () => ({ TraceRow: () => null }));
vi.mock("./warmChat", () => ({ useWarmChat: () => false }));

const receipt: OpsReportReceiptBlock = {
  reportId: 5,
  targetRoomId: 20,
  targetRoomName: "ops",
  reportMessageId: 200,
  reportedAt: "2026-12-24T19:30:00.000Z",
  status: "investigating",
};

const incident: IncidentReportBlock = {
  reportId: 5,
  status: "open",
  reportedAt: "2026-12-24T19:30:00.000Z",
  note: "Stalled turn",
  source: {
    spaceId: 2,
    spaceName: "Workspace",
    roomId: 14,
    roomName: "general",
    roomKind: "ongoing",
    messageId: 99,
    messageAt: "2026-12-24T19:25:00.000Z",
    authorKind: "assistant",
    authorLabel: "Lead",
    authorIsGuest: false,
    excerpt: "Cut off [secret: sk-…]",
    deepLink: "opensecond://room/14?message=99",
  },
  runtime: {
    runId: 3,
    model: "model-b",
    driver: "acp",
  },
  context: [],
};

describe("Mobile Report to Ops", () => {
  it("keeps incident_report messages standalone outside EventBatch", () => {
    const e1: ChatMsg = { id: 1, mine: false, event: true, text: "- [checkin] am", time: "09:00", at: "2026-12-24T09:00:00Z" };
    const inc: ChatMsg = {
      id: 2,
      mine: true,
      event: true,
      text: "Incident #5",
      time: "09:01",
      at: "2026-12-24T09:01:00Z",
      blocks: [{ kind: "incident_report", payload: incident }],
    };
    const e2: ChatMsg = { id: 3, mine: false, event: true, text: "- [note] pm", time: "09:02", at: "2026-12-24T09:02:00Z" };
    expect(buildRows([e1, inc, e2]).map((r) => r.kind)).toEqual(["events", "message", "events"]);
  });

  it("extracts block helpers and sanitized tap-time telemetry", () => {
    expect(hasIncidentReportBlock([{ kind: "incident_report", payload: incident }])).toBe(true);
    expect(getIncidentReportBlock([{ kind: "incident_report", payload: incident }])?.reportId).toBe(5);
    expect(getOpsReportReceiptBlock([{ kind: "ops_report_receipt", payload: receipt }])?.status).toBe("investigating");
    expect(collectMobileOpsTelemetry({ noInternet: true, serverUnreachable: false, onFallback: false })).toEqual({
      appVersion: "0.1.0",
      platform: "ios",
      networkState: "no_internet",
      transport: "direct",
    });
  });

  it("renders OpsReportReceiptPill on both UserBubble and AssistantBubble and IncidentReportCard on UserBubble", () => {
    const userReceiptHtml = renderToStaticMarkup(
      <UserBubble messageId={1} text="hello" onLink={() => undefined} blocks={[{ kind: "ops_report_receipt", payload: receipt }]} />,
    );
    expect(userReceiptHtml).toContain("Investigating in #ops");
    expect(userReceiptHtml).toContain("ops-receipt-pill-5");

    const assistantReceiptHtml = renderToStaticMarkup(
      <AssistantBubble
        messageId={2}
        text="reply"
        onLink={() => undefined}
        taskStatus={() => undefined}
        blocks={[{ kind: "ops_report_receipt", payload: { ...receipt, status: "resolved" } }]}
      />,
    );
    expect(assistantReceiptHtml).toContain("Resolved in #ops");

    const cardHtml = renderToStaticMarkup(
      <UserBubble
        messageId={3}
        text="fallback markdown should not show"
        onLink={() => undefined}
        blocks={[{ kind: "incident_report", payload: incident }]}
      />,
    );
    expect(cardHtml).toContain("incident-report-card-5");
    expect(cardHtml).toContain("Cut off [secret: sk-…]");
    expect(cardHtml).not.toContain("fallback markdown should not show");
  });

  it("renders ReportToOpsSheet in loading state with message excerpt and no crash", () => {
    const html = renderToStaticMarkup(
      <ReportToOpsSheet
        message={{ id: 99, mine: false, text: "Something failed", time: "19:25", at: "2026-12-24T19:25:00.000Z" }}
        noInternet={false}
        serverUnreachable={false}
        onFallback={false}
        onClose={() => undefined}
        onJumpToRoomMessage={() => undefined}
      />,
    );
    expect(html).toContain("Report to #ops");
    expect(html).toContain("Loading redacted preview");
    expect(html).toContain("Something failed");
  });
});
