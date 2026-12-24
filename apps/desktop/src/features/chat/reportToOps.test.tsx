import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { computeOpsReportDigest, type OpsDigestAuthorKind } from "@opensecond/connect/ops-digest";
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
import { opsMismatchBanner } from "./opsFormatting.ts";
import { ReportToOpsDialog } from "./ReportToOpsDialog.tsx";

afterEach(() => {
  cleanup();
  localStorage.clear();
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
    reportedBy: "Alex",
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
      sessionId: "sess-8",
      model: "model-a",
      driver: "acp",
      machine: "Studio Mini",
      traceSteps: 3,
    },
    telemetry: {
      appVersion: "0.1.0",
      platform: "darwin",
      networkState: "online",
      transport: "direct",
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
      sessionId: "sess-8",
      model: "model-a",
      driver: "acp",
      machine: "Studio Mini",
      traceSteps: 3,
    },
    context: [
      {
        messageId: 41,
        at: "2026-12-24T19:24:00.000Z",
        authorKind: "owner",
        authorLabel: "Alex",
        excerpt: "Previous line [secret: xoxb-…]",
      },
    ],
    contextCount: 1,
    digestVersion: 1,
    digestFields: [],
    previewDigest: "digest-v1",
    ...overrides,
  };
}

function makeLiveStore(client: Partial<OpenSecondApiClient>, mode: "live" | "no_internet" | "offline" = "live") {
  const store = createWorkspaceStore({ demoMode: "preview" });
  const mockClient = client as unknown as OpenSecondApiClient;
  store.setState({
    connectionMode: mode,
    primaryUrl: "http://127.0.0.1:4321",
    activeRoom: 14,
    ownerName: "Alex",
    getClient: () => mockClient,
  });
  return store;
}

describe("Desktop Report to Ops", () => {
  it("matches all shared cross-language digest vectors", () => {
    const vectorPath = resolve(process.cwd(), "../../crates/opensecond-core/test_vectors/ops_report_digest_vectors.json");
    const parsed = JSON.parse(readFileSync(vectorPath, "utf8")) as {
      vectors: Array<{
        name: string;
        listVersion: number;
        authorKind: OpsDigestAuthorKind;
        messageId: number;
        messageExcerpt: string;
        note: string | null;
        includeContext: boolean;
        context: Array<{ id: number; text: string }>;
        expectedDigest: string;
      }>;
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
      text: "Incident #7",
      time: "09:01",
      at: "2026-12-24T09:01:00Z",
      blocks: [{ kind: "incident_report", payload: sampleIncident() }],
    };
    const e2: ChatMsg = { id: 3, mine: false, event: true, text: "- [note] pm", time: "09:02", at: "2026-12-24T09:02:00Z" };
    expect(buildRows([e1, inc, e2]).map((r) => r.kind)).toEqual(["events", "message", "events"]);
  });

  it("shows plain copy, reveals nearby messages inline, expands detail chips, and computes shared digest on submit", async () => {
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
            <ReportToOpsDialog message={msg} roomId={14} roomName="general" spaceName="Workspace" onClose={onClose} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    await waitFor(() => expect(screen.getByTestId("ops-preview-excerpt")).toHaveTextContent("Partial response [secret: sk-…]"));
    expect(screen.getByText("#ops gets your name and only this")).toBeTruthy();
    expect(screen.getByText("Add a note (optional)")).toBeTruthy();

    // Toggling nearby reveals messages inline above quote immediately (no View button).
    expect(screen.queryByTestId("ops-context-preview-toggle")).toBeNull();
    const checkbox = screen.getByTestId("ops-include-context");
    expect(checkbox).not.toBeChecked();
    fireEvent.click(checkbox);
    expect(screen.getByTestId("ops-inline-context")).toHaveTextContent("Previous line [secret: xoxb-…]");

    // Expandable detail chips expose all attached fields.
    const runChip = screen.getByTestId("ops-detail-chip-run");
    expect(runChip).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(runChip);
    expect(runChip).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByTestId("ops-detail-panel-run")).toHaveTextContent("Studio Mini");
    expect(screen.getByTestId("ops-detail-panel-run")).toHaveTextContent("sess-8");

    // Enter in note submits with client-computed SHA-256 digest.
    const noteInput = screen.getByTestId("ops-note-input");
    fireEvent.change(noteInput, { target: { value: "Stalled reply" } });
    fireEvent.keyDown(noteInput, { key: "Enter" });

    await waitFor(() => expect(reportMessageToOps).toHaveBeenCalledTimes(1));
    const expectedDigest = computeOpsReportDigest({
      listVersion: 1,
      authorKind: "agent",
      messageId: 42,
      messageExcerpt: "Partial response [secret: sk-…]",
      note: "Stalled reply",
      includeContext: true,
      context: [{ id: 41, text: "Previous line [secret: xoxb-…]" }],
    });
    expect(reportMessageToOps.mock.calls[0]?.[0]).toMatchObject({
      messageId: 42,
      note: "Stalled reply",
      includeContext: true,
      digestVersion: 1,
      previewDigest: expectedDigest,
      reporterName: "Alex",
    });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("blocks send when online preview fails and offers Try again", async () => {
    const opsReportPreview = vi.fn().mockRejectedValueOnce(new ApiError(500, "Server error")).mockResolvedValueOnce(samplePreview());
    const store = makeLiveStore({ opsReportPreview });

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <ReportToOpsDialog
              message={{ id: 42, mine: false, text: "hello", time: "19:25", at: "2026-12-24T19:25:00.000Z" }}
              onClose={() => undefined}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    await waitFor(() => expect(screen.getByTestId("ops-report-error")).toHaveAttribute("role", "alert"));
    expect(screen.getByTestId("ops-report-submit")).toBeDisabled();
    fireEvent.click(screen.getByTestId("ops-retry-preview"));
    await waitFor(() => expect(screen.getByTestId("ops-report-submit")).not.toBeDisabled());
  });

  it("shows 409 diff banner, updates redacted note, flags changed message, and moves focus to Send", async () => {
    const refreshedPreview = samplePreview({
      source: { ...samplePreview().source, excerpt: "Edited response" },
    });
    const opsReportPreview = vi.fn().mockResolvedValueOnce(samplePreview());
    const reportMessageToOps = vi
      .fn()
      .mockRejectedValueOnce(
        new ApiError(
          409,
          opsMismatchBanner("note_redacted"),
          {
            code: "preview_mismatch",
            error: opsMismatchBanner("note_redacted"),
            mismatch: {
              reason: "note_redacted",
              digestVersion: 1,
              digest: "new-digest",
              fields: [],
              excerpt: "Edited response",
              note: "my [secret]",
              context: [],
              preview: refreshedPreview,
            },
          },
          "preview_mismatch",
        ),
      )
      .mockRejectedValueOnce(
        new ApiError(
          409,
          opsMismatchBanner("message_changed"),
          {
            code: "preview_mismatch",
            error: opsMismatchBanner("message_changed"),
            mismatch: {
              reason: "message_changed",
              digestVersion: 1,
              digest: "new-digest-2",
              fields: [],
              excerpt: "Edited again",
              note: "my [secret]",
              context: [],
              preview: samplePreview({ source: { ...samplePreview().source, excerpt: "Edited again" } }),
            },
          },
          "preview_mismatch",
        ),
      );
    const store = makeLiveStore({ opsReportPreview, reportMessageToOps });

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <ReportToOpsDialog
              message={{ id: 42, mine: false, text: "hello", time: "19:25", at: "2026-12-24T19:25:00.000Z" }}
              onClose={() => undefined}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    await waitFor(() => expect(opsReportPreview).toHaveBeenCalledTimes(1));
    fireEvent.change(screen.getByTestId("ops-note-input"), { target: { value: "my raw" } });
    fireEvent.click(screen.getByTestId("ops-report-submit"));

    await waitFor(() => expect(screen.getByTestId("ops-mismatch-banner")).toHaveTextContent(opsMismatchBanner("note_redacted")));
    expect(screen.getByTestId("ops-mismatch-banner")).toHaveAttribute("role", "alert");
    expect(screen.getByTestId("ops-note-input")).toHaveValue("my [secret]");
    await waitFor(() => expect(document.activeElement).toBe(screen.getByTestId("ops-report-submit")));

    fireEvent.click(screen.getByTestId("ops-report-submit"));
    await waitFor(() => expect(screen.getByTestId("ops-mismatch-banner")).toHaveTextContent(opsMismatchBanner("message_changed")));
    expect(screen.getByTestId("ops-message-changed-badge")).toHaveTextContent("Changed");
  });

  it("queues offline reports, handles review/discard on reconnect, and clears on sign-out", async () => {
    const reportMessageToOps = vi.fn().mockRejectedValueOnce(
      new ApiError(
        409,
        opsMismatchBanner("message_changed"),
        {
          code: "preview_mismatch",
          error: opsMismatchBanner("message_changed"),
          mismatch: {
            reason: "message_changed",
            digestVersion: 1,
            digest: "d2",
            fields: [],
            excerpt: "changed",
            note: "kept",
            context: [],
            preview: samplePreview({ source: { ...samplePreview().source, excerpt: "changed" } }),
          },
        },
        "preview_mismatch",
      ),
    );
    const store = makeLiveStore({ reportMessageToOps }, "no_internet");
    const onClose = vi.fn();

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <ReportToOpsDialog
              message={{ id: 42, mine: false, text: "offline msg", time: "19:25", at: "2026-12-24T19:25:00.000Z" }}
              roomId={14}
              roomName="general"
              onClose={onClose}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId("ops-offline-hint")).toHaveTextContent("You're offline. It sends when you're back.");
    expect(screen.queryByTestId("ops-include-context")).toBeNull();
    fireEvent.change(screen.getByTestId("ops-note-input"), { target: { value: "kept" } });
    fireEvent.click(screen.getByTestId("ops-report-submit"));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(store.getState().opsOutboxByMessage[42]?.status).toBe("pending");

    // Reconnect and drain -> 409 puts entry into review.
    store.setState({ connectionMode: "live" });
    await store.getState().drainOpsOutbox();
    expect(store.getState().opsOutboxByMessage[42]?.status).toBe("review");
    expect(store.getState().opsOutboxByMessage[42]?.payload.reviewReason).toBe("message_changed");

    // Clear on sign-out wipes localStorage and store map.
    store.getState().clearOpsOutbox();
    expect(store.getState().opsOutboxByMessage).toEqual({});
  });

  it("renders single bug menu item in More menu (no standalone hover report button) and renders receipt pills", async () => {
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

    // No standalone alert-circle report buttons in hover rows.
    expect(screen.queryByTestId("report-ops-btn-10")).toBeNull();
    expect(screen.queryByTestId("report-ops-btn-11")).toBeNull();
    expect(await screen.findByTestId("ops-receipt-pill-11")).toHaveTextContent("Reported to #ops");

    // Open More menu on reportable message -> shows single Report to Ops item with subtitle.
    fireEvent.click(screen.getByTestId("message-more-btn-11"));
    expect(screen.getByText("Report to Ops")).toBeTruthy();
    expect(screen.getByText("Something in OpenSecond broke")).toBeTruthy();

    fireEvent.click(screen.getByTestId("ops-receipt-pill-11"));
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

  it("renders polished IncidentReportCard, omits Model/Run when runtime is null, supports Report again, and transitions forward", async () => {
    const updateOpsReportStatus = vi.fn().mockResolvedValue({
      ok: true,
      reportId: 7,
      status: "investigating",
      receipt: sampleReceipt({ status: "investigating", pickedUpBy: "Alex" }),
      incident: sampleIncident({ status: "investigating", pickedUpBy: "Alex" }),
    });
    const store = makeLiveStore({ updateOpsReportStatus });
    const jumpSpy = vi.spyOn(store.getState(), "jumpToMessage").mockResolvedValue(false);
    const onReportAgain = vi.fn();

    const { rerender } = render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <IncidentReportCard block={sampleIncident({ source: { ...sampleIncident().source, authorIsGuest: true } })} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    expect(screen.getByText(/Alex reported/)).toBeTruthy();
    expect(screen.queryByText(/Captured/)).toBeNull();
    expect(screen.getByText("Guest")).toBeTruthy();
    expect(screen.getByTestId("incident-status-badge-7")).toHaveTextContent("Open");
    const detailsToggle = screen.getByTestId("incident-details-toggle-7");
    expect(detailsToggle).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(detailsToggle);
    expect(detailsToggle).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText("Studio Mini")).toBeTruthy();

    fireEvent.click(screen.getByTestId("incident-jump-source-7"));
    await waitFor(() => expect(jumpSpy).toHaveBeenCalledWith(14, 42));
    await waitFor(() => expect(screen.getByText("The message was deleted")).toBeTruthy());

    fireEvent.click(screen.getByTestId("incident-investigate-7"));
    await waitFor(() =>
      expect(updateOpsReportStatus).toHaveBeenCalledWith(7, {
        status: "investigating",
      }),
    );

    rerender(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <IncidentReportCard
              block={sampleIncident({
                note: undefined,
                runtime: null,
                status: "resolved",
                resolvedAt: "2026-12-24T19:45:00.000Z",
              })}
              onReportAgain={onReportAgain}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    expect(screen.getByText("Problem with Lead's message")).toBeTruthy();
    expect(screen.queryByText("Model")).toBeNull();
    expect(screen.getByTestId("incident-status-badge-7")).toHaveTextContent(/Resolved ·/);
    fireEvent.click(screen.getByTestId("incident-report-again-7"));
    expect(onReportAgain).toHaveBeenCalledTimes(1);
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
