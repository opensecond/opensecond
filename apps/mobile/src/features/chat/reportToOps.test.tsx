import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { resolve } from "node:path";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { computeOpsReportDigest, type OpsDigestAuthorKind } from "@opensecond/connect/ops-digest";
import type { ChatMsg, IncidentReportBlock, OpsReportReceiptBlock } from "@/api";
import type { LocalOpsReportEntry } from "@/sync/outbox";
import { AssistantBubble, UserBubble } from "./Bubbles";
import { IncidentReportCard } from "./IncidentReportCard";
import { OpsReportReceiptPill } from "./OpsReportReceiptPill";
import {
  buildOpsDetailChips,
  buildOpsMenuDescriptor,
  collectMobileOpsTelemetry,
  formatOpsNetworkState,
  formatOpsPlatform,
  formatOpsTransport,
  getIncidentReportBlock,
  getOpsReportReceiptBlock,
  hasIncidentReportBlock,
  opsMismatchBanner,
} from "./opsTelemetry";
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
  syncEngine: {
    enqueueOpsReport: vi.fn(),
    updateAndResendOpsReport: vi.fn(),
    discardOpsReport: vi.fn(),
    retryOpsReport: vi.fn(),
  },
}));
vi.mock("@/theme", () => ({
  monoFont: "monospace",
  minTap: 44,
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
      danger: "#CC2222",
      onBubbleMine: "#111111",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 },
    radius: { sm: 8, md: 12, lg: 16, bubble: 22, pill: 999 },
    warm: { userBubble: "#EEE8DD" },
  }),
}));
vi.mock("react-native", () => ({
  AccessibilityInfo: { announceForAccessibility: vi.fn() },
  ActivityIndicator: () => <span data-activity-indicator="true" />,
  Linking: { openURL: vi.fn(async () => undefined) },
  Platform: { OS: "ios" },
  StyleSheet: { hairlineWidth: 1, create: <T,>(s: T) => s },
  View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  ScrollView: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  Pressable: ({
    children,
    testID,
    accessibilityLabel,
    accessibilityState,
    hitSlop,
  }: {
    children?: ReactNode;
    testID?: string;
    accessibilityLabel?: string;
    accessibilityState?: { expanded?: boolean };
    hitSlop?: { top?: number };
  }) => (
    <div data-testid={testID} aria-label={accessibilityLabel} aria-expanded={accessibilityState?.expanded} data-hitslop-top={hitSlop?.top}>
      {children}
    </div>
  ),
  Switch: ({ testID, value, accessibilityLabel }: { testID?: string; value?: boolean; accessibilityLabel?: string }) => (
    <input data-testid={testID} aria-label={accessibilityLabel} type="checkbox" readOnly checked={Boolean(value)} />
  ),
  TextInput: ({ placeholder, accessibilityLabel }: { placeholder?: string; accessibilityLabel?: string }) => (
    <input placeholder={placeholder} aria-label={accessibilityLabel} readOnly />
  ),
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
}));
vi.mock("react-native-reanimated", () => ({
  useReducedMotion: () => false,
}));
vi.mock("./ThreadUpdateRow", () => ({ ThreadUpdateRow: () => null }));
vi.mock("@/ui", () => ({
  Button: ({ label, disabled }: { label: string; disabled?: boolean }) => (
    <button type="button" disabled={disabled}>
      {label}
    </button>
  ),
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
  pickedUpBy: "Theo",
};

const incident: IncidentReportBlock = {
  reportId: 5,
  status: "open",
  reportedAt: "2026-12-24T19:30:00.000Z",
  reportedBy: "Alex",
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
    authorIsGuest: true,
    excerpt: "Cut off [secret: sk-…]",
    deepLink: "opensecond://room/14?message=99",
  },
  runtime: {
    runId: 3,
    sessionId: "sess-1",
    model: "model-b",
    driver: "acp",
    machine: "Studio Mini",
    traceSteps: 7,
  },
  telemetry: {
    appVersion: "0.1.0",
    platform: "ios",
    networkState: "online",
    transport: "direct",
  },
  context: [],
};

describe("Mobile Report to Ops", () => {
  it("matches all shared cross-language digest vectors", () => {
    const vectorPath = resolve(process.cwd(), "../../crates/opensecond-core/test_vectors/ops_report_digest_vectors.json");
    const parsed = JSON.parse(readFileSync(vectorPath, "utf8")) as {
      vectors: {
        name: string;
        listVersion: number;
        authorKind: OpsDigestAuthorKind;
        messageId: number;
        messageExcerpt: string;
        note: string | null;
        includeContext: boolean;
        context: { id: number; text: string }[];
        expectedDigest: string;
      }[];
    };
    expect(parsed.vectors.length).toBeGreaterThanOrEqual(10);
    for (const v of parsed.vectors) {
      expect(
        computeOpsReportDigest({
          listVersion: v.listVersion,
          authorKind: v.authorKind,
          messageId: v.messageId,
          messageExcerpt: v.messageExcerpt,
          note: v.note,
          includeContext: v.includeContext,
          context: v.context,
        }),
        v.name,
      ).toBe(v.expectedDigest);
    }
  });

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

  it("extracts block helpers, plain labels, mismatch banners, detail chips, and dynamic menu descriptors", () => {
    expect(hasIncidentReportBlock([{ kind: "incident_report", payload: incident }])).toBe(true);
    expect(getIncidentReportBlock([{ kind: "incident_report", payload: incident }])?.reportId).toBe(5);
    expect(getOpsReportReceiptBlock([{ kind: "ops_report_receipt", payload: receipt }])?.status).toBe("investigating");
    expect(collectMobileOpsTelemetry({ noInternet: true, serverUnreachable: false, onFallback: false })).toEqual({
      appVersion: "0.1.0",
      platform: "ios",
      networkState: "no_internet",
      transport: "direct",
    });
    expect(formatOpsNetworkState("no_internet")).toBe("Offline");
    expect(formatOpsNetworkState("offline")).toBe("Server unreachable");
    expect(formatOpsNetworkState("degraded")).toBe("Reconnecting");
    expect(formatOpsTransport("fallback")).toBe("Fallback");
    expect(formatOpsPlatform("ios")).toBe("iOS");
    expect(opsMismatchBanner("note_redacted")).toContain("hidden in your note");
    expect(opsMismatchBanner("message_deleted")).toBe("The message was deleted.");

    const agentChips = buildOpsDetailChips({
      source: incident.source,
      runtime: incident.runtime,
      telemetry: incident.telemetry,
    });
    expect(agentChips.map((c) => c.id)).toEqual(["room", "model", "run", "app", "network"]);
    expect(agentChips.find((c) => c.id === "run")?.rows).toContainEqual({ label: "Computer", value: "Studio Mini" });
    expect(agentChips.find((c) => c.id === "run")?.rows).toContainEqual({ label: "Steps", value: "7 (only the number)" });
    expect(agentChips.find((c) => c.id === "app")?.label).toBe("0.1.0 on iOS");

    const humanChips = buildOpsDetailChips({
      source: { ...incident.source, authorKind: "owner" },
      runtime: null,
      telemetry: incident.telemetry,
    });
    expect(humanChips.map((c) => c.id)).toEqual(["room", "app", "network"]);

    expect(buildOpsMenuDescriptor(null, null)).toMatchObject({
      kind: "new",
      label: "Report to Ops",
      subtitle: "Something in OpenSecond broke",
      icon: "bug",
    });
    expect(buildOpsMenuDescriptor(receipt, null)).toMatchObject({ kind: "investigating", label: "Open the report", icon: "bug" });
    expect(buildOpsMenuDescriptor({ ...receipt, status: "resolved", resolvedAt: "2026-12-24T19:45:00Z" }, null)).toMatchObject({
      kind: "report_again",
      label: "Report again",
      icon: "bug",
    });

    const reviewEntry: LocalOpsReportEntry = {
      clientId: "cid-1",
      status: "review",
      lastError: "Changed",
      payload: {
        roomId: 14,
        messageId: 99,
        includeContext: false,
        digestVersion: 1,
        previewDigest: "d",
        clientReportId: "cid-1",
        clientReportedAt: "2026-12-24T19:30:00Z",
        reviewReason: "message_changed",
        reviewMessage: opsMismatchBanner("message_changed"),
      },
    };
    expect(buildOpsMenuDescriptor(null, reviewEntry)).toMatchObject({ kind: "review", label: "Review before sending", icon: "bug" });
    expect(buildOpsMenuDescriptor(null, { ...reviewEntry, status: "pending" })).toMatchObject({
      subtitle: "Waiting to send. Open or discard",
    });
    expect(buildOpsMenuDescriptor(null, { ...reviewEntry, status: "sending" })).toMatchObject({ subtitle: "Sending now", disabled: true });
    expect(buildOpsMenuDescriptor(null, { ...reviewEntry, status: "failed" })).toMatchObject({
      subtitle: "Didn't send. Your note is kept",
    });
  });

  it("renders OpsReportReceiptPill local states and hitSlop, plus IncidentReportCard polish", () => {
    const localBase: LocalOpsReportEntry = {
      clientId: "c1",
      status: "pending",
      lastError: null,
      payload: {
        roomId: 14,
        messageId: 99,
        targetRoomName: "ops",
        includeContext: false,
        digestVersion: 1,
        previewDigest: "d",
        clientReportId: "c1",
        clientReportedAt: "2026-12-24T19:30:00Z",
      },
    };
    expect(renderToStaticMarkup(<OpsReportReceiptPill localEntry={localBase} />)).toContain("Will send when you&#x27;re back online");
    expect(renderToStaticMarkup(<OpsReportReceiptPill localEntry={localBase} serverUnreachable />)).toContain(
      "Can&#x27;t reach your server",
    );
    expect(renderToStaticMarkup(<OpsReportReceiptPill localEntry={{ ...localBase, status: "sending" }} />)).toContain("Sending to #ops");
    expect(renderToStaticMarkup(<OpsReportReceiptPill localEntry={{ ...localBase, status: "review" }} />)).toContain(
      "Review before sending",
    );
    expect(renderToStaticMarkup(<OpsReportReceiptPill localEntry={{ ...localBase, status: "review" }} />)).toContain("eye-outline");
    expect(renderToStaticMarkup(<OpsReportReceiptPill localEntry={{ ...localBase, status: "pending" }} />)).toContain("time-outline");
    expect(renderToStaticMarkup(<OpsReportReceiptPill localEntry={{ ...localBase, status: "failed" }} />)).toContain("refresh-outline");
    expect(renderToStaticMarkup(<OpsReportReceiptPill localEntry={{ ...localBase, status: "failed" }} />)).toContain("Try again");
    const openPillHtml = renderToStaticMarkup(<OpsReportReceiptPill receipt={{ ...receipt, status: "open" }} />);
    expect(openPillHtml).toContain("Reported to #ops");
    expect(openPillHtml).toContain("bug");
    expect(openPillHtml).toContain("chevron-forward");
    expect(openPillHtml).toContain('data-hitslop-top="11"');

    const userReceiptHtml = renderToStaticMarkup(
      <UserBubble messageId={1} text="hello" onLink={() => undefined} blocks={[{ kind: "ops_report_receipt", payload: receipt }]} />,
    );
    expect(userReceiptHtml).toContain("Investigating in #ops");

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
      <IncidentReportCard
        block={{
          ...incident,
          status: "investigating",
          pickedUpBy: "Theo",
          note: undefined,
          runtime: null,
          context: [{ messageId: 10, at: "2026-12-24T19:20:00Z", authorKind: "owner", authorLabel: "Alex", excerpt: "Earlier line" }],
        }}
        onJumpToMessage={() => undefined}
      />,
    );
    expect(cardHtml).toContain("Alex reported");
    expect(cardHtml).not.toContain("Captured");
    expect(cardHtml).toContain("Investigating · Theo");
    expect(cardHtml).toContain("Problem with Lead&#x27;s message");
    expect(cardHtml).toContain("Guest");
    expect(cardHtml).toContain("All details");
    expect(cardHtml).toContain("1 nearby message");
    expect(cardHtml).toContain("0.1.0 on iOS");
    expect(cardHtml).toContain("Go to message");
    expect(cardHtml).not.toContain("Model");
    expect(cardHtml).not.toContain("run:");

    const resolvedCardHtml = renderToStaticMarkup(
      <IncidentReportCard
        block={{ ...incident, status: "resolved", resolvedAt: "2026-12-24T19:45:00Z" }}
        onReportAgain={() => undefined}
      />,
    );
    expect(resolvedCardHtml).toContain("Resolved ·");
    expect(resolvedCardHtml).toContain("Report again");
  });

  it("renders ReportToOpsSheet offline, plain copy, review banner, and message_deleted discard-only state", () => {
    const offlineHtml = renderToStaticMarkup(
      <ReportToOpsSheet
        message={{ id: 99, mine: false, text: "Something failed", time: "19:25", at: "2026-12-24T19:25:00.000Z" }}
        roomId={14}
        roomName="general"
        spaceName="Workspace"
        noInternet
        serverUnreachable={false}
        onFallback={false}
        onClose={() => undefined}
        onJumpToRoomMessage={() => undefined}
      />,
    );
    expect(offlineHtml).toContain("#ops gets your name and this");
    expect(offlineHtml).toContain("Add a note (optional)");
    expect(offlineHtml).toContain("0/280");
    expect(offlineHtml).toContain("You&#x27;re offline. It sends when you&#x27;re back.");
    expect(offlineHtml).toContain("Added when it sends: model, what it runs on");
    expect(offlineHtml).toContain("Send to #ops");
    expect(offlineHtml).not.toContain("ops-include-context");

    const humanOfflineHtml = renderToStaticMarkup(
      <ReportToOpsSheet
        message={{ id: 100, mine: true, text: "My own message", time: "19:25", at: "2026-12-24T19:25:00.000Z" }}
        roomId={14}
        roomName="general"
        spaceName="Workspace"
        noInternet
        serverUnreachable={false}
        onFallback={false}
        onClose={() => undefined}
        onJumpToRoomMessage={() => undefined}
      />,
    );
    expect(humanOfflineHtml).toContain("Added when it sends: linked task. Keys and passwords are hidden.");

    const deletedEntry: LocalOpsReportEntry = {
      clientId: "cid-del",
      status: "review",
      lastError: "The message was deleted.",
      payload: {
        roomId: 14,
        messageId: 99,
        targetRoomName: "ops",
        includeContext: false,
        digestVersion: 1,
        previewDigest: "d",
        clientReportId: "cid-del",
        clientReportedAt: "2026-12-24T19:30:00Z",
        reviewReason: "message_deleted",
        reviewMessage: "The message was deleted.",
      },
    };
    const deletedHtml = renderToStaticMarkup(
      <ReportToOpsSheet
        message={{ id: 99, mine: false, text: "Gone", time: "19:25", at: "2026-12-24T19:25:00.000Z" }}
        roomId={14}
        localEntry={deletedEntry}
        noInternet={false}
        serverUnreachable={false}
        onFallback={false}
        onClose={() => undefined}
        onJumpToRoomMessage={() => undefined}
      />,
    );
    expect(deletedHtml).toContain("The message was deleted.");
    expect(deletedHtml).toContain("Discard report");
    expect(deletedHtml).not.toContain("Send to #ops");
  });
});
