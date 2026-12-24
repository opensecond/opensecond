import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, type OpenSecondApiClient } from "@/api/client.ts";
import type { ChatMsg, IncidentReportBlock, OpsReportPreviewResponse, OpsReportReceiptBlock } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { createLiveStore } from "@/state/liveStore.ts";
import { createSyncController } from "@/state/workspaceStore/sync.ts";
import type { WorkspaceRuntime } from "@/state/workspaceStore/types.ts";
import { buildRows } from "./eventRows.ts";
import { IncidentReportCard } from "./IncidentReportCard.tsx";
import { MessageBubble } from "./MessageBubble.tsx";
import { OpsReportReceiptPill } from "./OpsReportReceiptPill.tsx";
import { ReportToOpsDialog } from "./ReportToOpsDialog.tsx";

afterEach(() => {
  cleanup();
});

function sampleReceipt(overrides?: Partial<OpsReportReceiptBlock>): OpsReportReceiptBlock {
  return {
    reportId: 7,
    targetRoomId: 20,
    targetRoomName: "ops",
    reportMessageId: 500,
    reportedAt: "2026-12-24T19:30:00.000Z",
    status: "open",
    ...overrides,
  };
}

function sampleIncident(overrides?: Partial<IncidentReportBlock>): IncidentReportBlock {
  return {
    reportId: 7,
    status: "open",
    reportedAt: "2026-12-24T19:30:00.000Z",
    note: "Reply stalled right after model switch",
    source: {
      spaceId: 2,
      spaceName: "Workspace",
      roomId: 14,
      roomName: "general",
      roomKind: "ongoing",
      messageId: 42,
      messageAt: "2026-12-24T19:25:00.000Z",
      authorKind: "assistant",
      authorLabel: "Lead",
      authorIsGuest: false,
      excerpt: "Partial response [secret: sk-…]",
      deepLink: "opensecond://room/14?message=42",
    },
    runtime: {
      runId: 8,
      model: "model-a",
      driver: "acp",
      machine: "runner-1",
      traceSteps: 3,
    },
    context: [],
    ...overrides,
  };
}

function samplePreview(overrides?: Partial<OpsReportPreviewResponse>): OpsReportPreviewResponse {
  return {
    targetRoomId: 20,
    targetRoomName: "ops",
    source: {
      spaceId: 2,
      spaceName: "Workspace",
      roomId: 14,
      roomName: "general",
      roomKind: "ongoing",
      messageId: 42,
      messageAt: "2026-12-24T19:25:00.000Z",
      authorKind: "assistant",
      authorLabel: "Lead",
      authorIsGuest: false,
      excerpt: "Partial response [secret: sk-…]",
      deepLink: "opensecond://room/14?message=42",
    },
    runtime: {
      runId: 8,
      model: "model-a",
      driver: "acp",
    },
    context: [
      {
        messageId: 41,
        at: "2026-12-24T19:24:00.000Z",
        authorKind: "owner",
        authorLabel: "Owner",
        excerpt: "Previous line [secret: xoxb-…]",
      },
    ],
    contextCount: 1,
    previewDigest: "digest-v1",
    ...overrides,
  };
}

function makeLiveStore(client: Partial<OpenSecondApiClient>) {
  const store = createWorkspaceStore({ demoMode: "preview" });
  const mockClient = client as unknown as OpenSecondApiClient;
  store.setState({
    connectionMode: "live",
    activeRoom: 14,
    getClient: () => mockClient,
  });
  return store;
}

describe("Desktop Report to Ops", () => {
  it("keeps incident_report messages standalone outside EventBatch", () => {
    const e1: ChatMsg = { id: 1, mine: false, event: true, text: "- [checkin] am", time: "09:00", at: "2026-12-24T09:00:00Z" };
    const inc: ChatMsg = {
      id: 2,
      mine: true,
      event: true,
      text: "Incident #7",
      time: "09:01",
      at: "2026-12-24T09:01:00Z",
      blocks: [{ kind: "incident_report", payload: sampleIncident() }],
    };
    const e2: ChatMsg = { id: 3, mine: false, event: true, text: "- [note] pm", time: "09:02", at: "2026-12-24T09:02:00Z" };
    expect(buildRows([e1, inc, e2]).map((r) => r.kind)).toEqual(["events", "message", "events"]);
  });

  it("defaults includeContext to false, previews redacted context, and forwards previewDigest", async () => {
    const opsReportPreview = vi.fn().mockResolvedValue(samplePreview());
    const reportMessageToOps = vi.fn().mockResolvedValue({
      ok: true,
      alreadyReported: false,
      reportId: 7,
      targetRoomId: 20,
      targetRoomName: "ops",
      reportMessageId: 500,
      sourceRoomId: 14,
      sourceMessageId: 42,
      receipt: sampleReceipt(),
      incident: sampleIncident(),
    });
    const store = makeLiveStore({ opsReportPreview, reportMessageToOps });
    const onClose = vi.fn();
    const msg: ChatMsg = { id: 42, mine: false, text: "raw secret text", time: "19:25", at: "2026-12-24T19:25:00.000Z" };

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <ReportToOpsDialog message={msg} onClose={onClose} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    await waitFor(() => expect(screen.getByTestId("ops-preview-excerpt")).toHaveTextContent("Partial response [secret: sk-…]"));
    const checkbox = screen.getByTestId("ops-include-context");
    expect(checkbox).not.toBeChecked();

    fireEvent.click(screen.getByTestId("ops-context-preview-toggle"));
    expect(screen.getByText(/Previous line \[secret: xoxb-…\]/)).toBeTruthy();

    fireEvent.click(screen.getByTestId("ops-report-submit"));
    await waitFor(() => expect(reportMessageToOps).toHaveBeenCalledTimes(1));
    expect(reportMessageToOps).toHaveBeenCalledTimes(1);
    const firstPayload = reportMessageToOps.mock.calls[0]?.[0] as {
      messageId: number;
      includeContext: boolean;
      previewDigest: string;
      clientReportId: string;
      clientReportedAt: string;
    };
    expect(firstPayload.messageId).toBe(42);
    expect(firstPayload.includeContext).toBe(false);
    expect(firstPayload.previewDigest).toBe("digest-v1");
    expect(typeof firstPayload.clientReportId).toBe("string");
    expect(typeof firstPayload.clientReportedAt).toBe("string");
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("refreshes preview on 409 preview_mismatch and passes previousReportId for Report again", async () => {
    const opsReportPreview = vi
      .fn()
      .mockResolvedValueOnce(samplePreview({ previewDigest: "digest-old" }))
      .mockResolvedValueOnce(
        samplePreview({
          previewDigest: "digest-new",
          existingReport: sampleReceipt({ status: "resolved", resolution: "Patched retry guard" }),
        }),
      );
    const reportMessageToOps = vi
      .fn()
      .mockRejectedValueOnce(new ApiError(409, "Preview changed", { code: "preview_mismatch" }, "preview_mismatch"))
      .mockResolvedValueOnce({
        ok: true,
        alreadyReported: false,
        reportId: 8,
        targetRoomId: 20,
        targetRoomName: "ops",
        reportMessageId: 501,
        sourceRoomId: 14,
        sourceMessageId: 42,
        receipt: sampleReceipt({ reportId: 8, previousReportId: 7 }),
        incident: sampleIncident({ reportId: 8, previousReportId: 7 }),
      });
    const store = makeLiveStore({ opsReportPreview, reportMessageToOps });
    const onClose = vi.fn();

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <ReportToOpsDialog
              message={{ id: 42, mine: false, text: "hello", time: "19:25", at: "2026-12-24T19:25:00.000Z" }}
              onClose={onClose}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    await waitFor(() => expect(opsReportPreview).toHaveBeenCalledTimes(1));
    fireEvent.click(screen.getByTestId("ops-report-submit"));

    await waitFor(() => expect(screen.getByTestId("ops-report-error")).toHaveTextContent(/changed since preview/i));
    await waitFor(() => expect(screen.getByTestId("ops-report-again")).toBeTruthy());

    fireEvent.click(screen.getByTestId("ops-report-again"));
    await waitFor(() => expect(reportMessageToOps).toHaveBeenCalledTimes(2));
    expect(reportMessageToOps.mock.calls[1]?.[0]).toMatchObject({
      messageId: 42,
      previousReportId: 7,
      previewDigest: "digest-new",
    });
  });

  it("renders OpsReportReceiptPill on both owner and assistant messages and gates report button by canReport", () => {
    const store = makeLiveStore({});
    const jumpSpy = vi.spyOn(store.getState(), "jumpToMessage").mockResolvedValue(true);
    const noop = () => undefined;
    const msgMine: ChatMsg = {
      id: 10,
      mine: true,
      text: "owner msg",
      time: "19:00",
      at: "2026-12-24T19:00:00.000Z",
      blocks: [{ kind: "ops_report_receipt", payload: sampleReceipt({ reportId: 11 }) }],
    };
    const msgBot: ChatMsg = {
      id: 11,
      mine: false,
      text: "bot msg",
      time: "19:01",
      at: "2026-12-24T19:01:00.000Z",
      blocks: [{ kind: "ops_report_receipt", payload: sampleReceipt({ reportId: 12, status: "investigating" }) }],
    };

    const { rerender } = render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <MessageBubble
              message={msgMine}
              authorLabel="Lead"
              isPinned={false}
              isHighlighted={false}
              onReply={noop}
              onJumpToMessage={noop}
              onPinToggle={() => Promise.resolve()}
              onOpenReport={noop}
              onOpenTrace={noop}
              onNavigate={noop}
              onOpenExternal={noop}
              canReport={false}
              onReportToOps={noop}
            />
            <MessageBubble
              message={msgBot}
              authorLabel="Lead"
              isPinned={false}
              isHighlighted={false}
              onReply={noop}
              onJumpToMessage={noop}
              onPinToggle={() => Promise.resolve()}
              onOpenReport={noop}
              onOpenTrace={noop}
              onNavigate={noop}
              onOpenExternal={noop}
              canReport={true}
              onReportToOps={noop}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    expect(screen.queryByTestId("report-ops-btn-10")).toBeNull();
    expect(screen.getByTestId("report-ops-btn-11")).toBeTruthy();
    expect(screen.getByTestId("ops-receipt-pill-11")).toHaveTextContent("Reported to #ops");
    expect(screen.getByTestId("ops-receipt-pill-12")).toHaveTextContent("Investigating in #ops");

    fireEvent.click(screen.getByTestId("ops-receipt-pill-12"));
    expect(jumpSpy).toHaveBeenCalledWith(20, 500);

    rerender(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <OpsReportReceiptPill receipt={sampleReceipt({ reportId: 13, status: "resolved" })} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId("ops-receipt-pill-13")).toHaveTextContent("Resolved in #ops");
  });

  it("renders IncidentReportCard and transitions status forward", async () => {
    const updateOpsReportStatus = vi.fn().mockResolvedValue({
      ok: true,
      reportId: 7,
      status: "investigating",
      receipt: sampleReceipt({ status: "investigating" }),
      incident: sampleIncident({ status: "investigating" }),
    });
    const store = makeLiveStore({ updateOpsReportStatus });

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <IncidentReportCard block={sampleIncident()} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId("incident-status-badge-7")).toHaveTextContent("Open");
    fireEvent.click(screen.getByTestId("incident-forensics-toggle-7"));
    expect(screen.getByText("model:model-a")).toBeTruthy();
    expect(screen.queryByText(/account:/i)).toBeNull();

    fireEvent.click(screen.getByTestId("incident-investigate-7"));
    await waitFor(() =>
      expect(updateOpsReportStatus).toHaveBeenCalledWith(7, {
        status: "investigating",
      }),
    );
  });

  it("suppresses duplicate OS notifications when chat_message updates an existing message in place", async () => {
    const notify = vi.fn().mockResolvedValue(undefined);
    const prevWindowApi = (window as { opensecond?: unknown }).opensecond;
    (window as { opensecond?: unknown }).opensecond = { shell: { notify } };
    const prevHidden = Object.getOwnPropertyDescriptor(document, "hidden");
    Object.defineProperty(document, "hidden", { configurable: true, value: true });

    let capturedStreamEvent: ((evt: { kind: string; payload: { turn: number; message: ChatMsg } }) => void) | null = null;
    const mockClient = {
      followRoomLive: vi.fn((opts: { onStreamEvent: typeof capturedStreamEvent }) => {
        capturedStreamEvent = opts.onStreamEvent;
        return Promise.resolve();
      }),
      resetStateCache: vi.fn(),
      getState: vi.fn(),
    } as unknown as OpenSecondApiClient;

    try {
      const store = makeLiveStore(mockClient);
      store.setState({
        activeRoom: 14,
        route: { kind: "room", roomId: 14 },
        roomMessages: {
          14: [{ id: 77, mine: false, text: "existing msg", time: "10:00", at: "2026-12-24T10:00:00.000Z" }],
        },
        state: {
          room: 14,
          chat: [{ id: 77, mine: false, text: "existing msg", time: "10:00", at: "2026-12-24T10:00:00.000Z" }],
          rooms: [
            {
              id: 14,
              name: "general",
              unread: 0,
              needs: 0,
              busy: false,
              active: true,
              status: "active",
              working: [],
              lastMine: false,
              groupBriefVersion: 0,
            },
          ],
        } as never,
      });

      const rt = {
        client: mockClient,
        liveStore: createLiveStore(),
        sseAbort: null,
        connSseAbort: null,
        pollTimer: null,
        notifiedMsgIds: new Set<number>(),
      } as unknown as WorkspaceRuntime;
      const sync = createSyncController(rt, store.setState, store.getState);
      sync.startRoomStream(mockClient, 14);
      expect(capturedStreamEvent).not.toBeNull();

      capturedStreamEvent!({
        kind: "chat_message",
        payload: {
          turn: 1,
          message: {
            id: 77,
            mine: false,
            text: "existing msg",
            time: "10:00",
            at: "2026-12-24T10:00:00.000Z",
            blocks: [{ kind: "ops_report_receipt", payload: sampleReceipt({ reportId: 99 }) }],
          },
        },
      });

      await Promise.resolve();
      sync.stopRoomStream();
      expect(notify).not.toHaveBeenCalled();
      expect(store.getState().roomMessages[14]?.[0]?.blocks).toHaveLength(1);
    } finally {
      (window as { opensecond?: unknown }).opensecond = prevWindowApi;
      if (prevHidden) Object.defineProperty(document, "hidden", prevHidden);
      else delete (document as { hidden?: boolean }).hidden;
    }
  });
});
