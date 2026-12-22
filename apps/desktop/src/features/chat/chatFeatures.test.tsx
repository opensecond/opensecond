import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ToastProvider, ThemeProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { ChatRoomView } from "./ChatRoomView.tsx";
import { BranchTaskDialog } from "./BranchTaskDialog.tsx";
import { EventBatch } from "./EventBatch.tsx";
import { LivePlanDock } from "./LivePlanDock.tsx";
import { LiveTurnView } from "./LiveTurnView.tsx";
import { MessageBubble } from "./MessageBubble.tsx";
import { MessageList } from "./MessageList.tsx";
import { PinnedMessagesBar } from "./PinnedMessagesBar.tsx";
import { TextPacer, chronicleHeaderLabel } from "./pacer.ts";
import { normalizeQuoteExcerpt, readDomMessageSelection, REPLY_QUOTE_MAX } from "./quoteSelection.ts";
import { QueuedMessagesTray } from "./QueuedMessagesTray.tsx";
import { RuntimeCapsule } from "./RuntimeCapsule.tsx";
import { resetRoomSidebar, roomSidebarStore } from "./sidebar/roomSidebarStore.ts";
import { resetPickerStore } from "@/features/providers/pickerStore.ts";
import { resetProvidersStore } from "@/features/providers/providersStore.ts";
import { taskKey } from "@/api/wire.ts";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { ChatMsg, OpenSecondState, PickerPage, ProvidersPage } from "@/api/types.ts";

afterEach(() => {
  cleanup();
  resetPickerStore();
  resetProvidersStore();
  resetRoomSidebar();
  vi.unstubAllGlobals();
  window.getSelection()?.removeAllRanges();
});

function renderWithProviders(ui: React.ReactNode, store = createWorkspaceStore({ demoMode: null }), options?: { reducedMotion?: boolean }) {
  const result = render(
    <ThemeProvider initialReducedMotion={options?.reducedMotion}>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return { ...result, store };
}

describe("TextPacer & Chronicle Spine heading", () => {
  it("smoothly paces text deltas and snaps immediately when reducedMotion is true", () => {
    const pacer = new TextPacer();
    const target = "Hello world from OpenSecond streaming pacer!";
    pacer.sync(1, target, false);
    expect(pacer.visible()).toBe("");
    expect(pacer.isCatchingUp()).toBe(true);

    pacer.tick(16, false);
    expect(pacer.visible().length).toBeGreaterThan(0);
    expect(pacer.visible().length).toBeLessThan(target.length);

    pacer.sync(1, target, true);
    expect(pacer.visible()).toBe(target);
    expect(pacer.isCatchingUp()).toBe(false);
  });

  it("deduplicates generic working lines in favor of concrete thinking headings", () => {
    expect(chronicleHeaderLabel("Working…", "Auditing IPC handlers")).toBe("Auditing IPC handlers");
    expect(chronicleHeaderLabel("Running Vitest suite", "Auditing IPC handlers")).toBe("Running Vitest suite");
    expect(chronicleHeaderLabel(null, null)).toBe("Working…");
  });
});

describe("Native DOM text-selection quoting", () => {
  it("normalizes excerpts and caps cleanly at 1000 characters", () => {
    expect(normalizeQuoteExcerpt("   \n\t  ")).toBeNull();
    expect(normalizeQuoteExcerpt("  selected phrase  ")).toBe("selected phrase");
    const longText = "a".repeat(REPLY_QUOTE_MAX + 50);
    expect(normalizeQuoteExcerpt(longText)?.length).toBe(REPLY_QUOTE_MAX);
  });

  it("extracts selection inside a single message bubble and ignores cross-bubble spans", () => {
    const container = document.createElement("div");
    const m1 = document.createElement("div");
    m1.dataset.messageId = "102";
    m1.textContent = "Highlighted clause inside bubble one.";
    const m2 = document.createElement("div");
    m2.dataset.messageId = "103";
    m2.textContent = "Different bubble two.";
    container.append(m1, m2);
    document.body.appendChild(container);

    const range = document.createRange();
    range.setStart(m1.firstChild!, 0);
    range.setEnd(m1.firstChild!, 18);
    const sel = window.getSelection()!;
    sel.removeAllRanges();
    sel.addRange(range);

    const single = readDomMessageSelection(container);
    expect(single?.messageId).toBe(102);
    expect(single?.excerpt).toBe("Highlighted clause");

    const cross = document.createRange();
    cross.setStart(m1.firstChild!, 0);
    cross.setEnd(m2.firstChild!, 5);
    sel.removeAllRanges();
    sel.addRange(cross);
    expect(readDomMessageSelection(container)).toBeNull();

    container.remove();
  });
});

describe("Flagship Chat UI surfaces", () => {
  it("renders one phase word, helper chips, the step trail, and the collapsible Plan Dock", () => {
    render(
      <ThemeProvider initialReducedMotion={true}>
        <div>
          <LiveTurnView
            onOpenLink={vi.fn()}
            live={{
              turn: 5,
              doing: "Thinking…",
              thinkingHeading: "Verifying SSE handoff",
              thinking: "Reviewing authoritative handoff across rooms.",
              text: "All invariants verified cleanly.",
              startedAt: new Date(Date.now() - 10_000).toISOString(),
              groups: [{ id: "g1", kind: "read", summary: "Read 2 files", status: "done", count: 2 }],
              subagents: [
                {
                  id: "s1",
                  role: "API Reviewer",
                  model: "claude-sonnet",
                  status: "running",
                  currentStep: "Inspecting openapi.json",
                  toolCount: 3,
                },
              ],
            }}
          />
          <LivePlanDock
            items={[
              { id: "1", title: "Wire API client", status: "done" },
              { id: "2", title: "Verify UI parity", status: "in_progress", activeLabel: "Testing Chronicle Spine" },
            ]}
          />
        </div>
      </ThemeProvider>,
    );

    const phase = screen.getByTestId("live-turn-phase");
    expect(phase).toHaveTextContent("Verifying SSE handoff");
    expect(phase.querySelector("[data-slot=phase]")).toHaveClass("eh-phase-shimmer");
    const chip = screen.getByTestId("helper-chip");
    expect(chip).toHaveTextContent("API Reviewer");
    expect(chip).toHaveTextContent("working");
    expect(screen.getByText("All invariants verified cleanly.")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /Show 1 step/i }));
    expect(screen.getByTestId("chronicle-spine-drawer")).toBeInTheDocument();
    expect(screen.getByText("Read 2 files")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /Turn plan: 1 of 2 done/i }));
    expect(screen.getByText("Wire API client")).toBeInTheDocument();
  });

  it("shows the phase word without a ticking timer and streams markdown without a stray pulsing dot", async () => {
    render(
      <ThemeProvider initialReducedMotion={false}>
        <LiveTurnView
          onOpenLink={vi.fn()}
          live={{
            turn: 9,
            doing: "Running: vitest",
            text: "Partial streamed reply while tools are running.",
            startedAt: new Date(Date.now() - 4_000).toISOString(),
          }}
        />
      </ThemeProvider>,
    );

    const phase = screen.getByTestId("live-turn-phase");
    expect(phase).toHaveTextContent("Running: vitest");
    expect(phase.querySelector("[data-slot=phase]")).toHaveClass("eh-phase-shimmer");
    expect(phase.textContent).not.toMatch(/\d+s\b/);
    expect(screen.queryByTestId("live-turn-activity-loader")).toBeNull();

    const bubble = await waitFor(() => {
      const el = screen.getByTestId("streaming-bubble");
      expect(el).toHaveTextContent("Partial streamed reply while tools are running.");
      return el;
    });

    expect(bubble.children).toHaveLength(1);
    expect(bubble.querySelector(".animate-pulse")).toBeNull();
    expect(bubble.querySelector('[aria-hidden="true"]')).toBeNull();
  });

  it("renders PinnedMessagesBar popover with Jump and optimistic Unpin rollback on failure", async () => {
    const onJump = vi.fn();
    const onUnpin = vi.fn(() => Promise.reject(new Error("Network offline")));

    render(
      <ThemeProvider>
        <ToastProvider>
          <PinnedMessagesBar
            roomId={1}
            pinned={[
              {
                id: 102,
                mine: false,
                at: "2026-12-03T06:00:00Z",
                pinnedAt: "2026-12-03T06:01:00Z",
                text: "Deploy checklist verified",
              },
            ]}
            onJumpToMessage={onJump}
            onUnpinMessage={onUnpin}
          />
        </ToastProvider>
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByRole("button", { name: /View 1 pinned message/i }));
    const popover = screen.getByTestId("pinned-messages-popover");
    expect(popover).toBeInTheDocument();
    fireEvent.click(popover.querySelector("button")!);
    expect(onJump).toHaveBeenCalledWith(102);

    fireEvent.click(screen.getByRole("button", { name: /View 1 pinned message/i }));
    fireEvent.click(screen.getByRole("button", { name: /Unpin/i }));
    expect(onUnpin).toHaveBeenCalledWith(102);
    await waitFor(() => {
      expect(screen.getByText("Could not unpin message")).toBeInTheDocument();
    });
  });

  it("supports QueuedMessagesTray Run now / Cancel and Composer Queue-vs-Interrupt toggle", async () => {
    const store = createWorkspaceStore({ demoMode: "queue" });
    renderWithProviders(<ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />, store);

    expect(screen.getByTestId("queued-messages-tray")).toBeInTheDocument();
    expect(screen.getByTestId("stop-turn-button")).toBeInTheDocument();
    expect(screen.queryByTestId("send-message-button")).not.toBeInTheDocument();

    fireEvent.change(screen.getByTestId("composer-input"), { target: { value: "Check status next" } });
    expect(screen.getByTestId("send-message-button")).toHaveAttribute("aria-label", "Queue");
    expect(screen.getByTestId("stop-turn-button")).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("busy-send-mode-toggle"));
    await waitFor(() => {
      expect(screen.getByTestId("send-message-button")).toHaveAttribute("aria-label", "Interrupt & send");
    });

    const cancelButtons = screen.getAllByRole("button", { name: /Cancel queued message/i });
    fireEvent.click(cancelButtons[0]!);
    await waitFor(() => {
      expect(store.getState().queuedByRoom[1]).toHaveLength(1);
    });

    const runNowBtn = screen.getByRole("button", { name: /Run now/i });
    fireEvent.click(runNowBtn);
    await waitFor(() => {
      expect(store.getState().queuedByRoom[1]).toHaveLength(0);
    });
  });

  it("opens HTML report side-by-side inside sandboxed iframe SplitPane", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    renderWithProviders(<ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />, store);

    fireEvent.click(screen.getByRole("button", { name: /Electron \+ Rust Hut Runtime Profile/i }));
    await waitFor(() => {
      expect(screen.getByTestId("report-panel")).toBeInTheDocument();
    });
    const iframe = screen.getByTitle("Electron + Rust Hut Runtime Profile");
    expect(iframe).toHaveAttribute("sandbox", "allow-scripts");

    fireEvent.click(screen.getByRole("button", { name: /Close report/i }));
    expect(screen.queryByTestId("report-panel")).not.toBeInTheDocument();
  });

  it("shows quota micro-bars ONLY for usage-backed providers and never synthetic bars on ACP/Gemini", async () => {
    const makePicker = (instanceId: string, driver: string, modelId: string, shortName: string): PickerPage => ({
      instances: [
        {
          id: instanceId,
          driver,
          device: "Home (PC)",
          label: instanceId,
          initials: driver === "acp" ? "GA" : "PC",
          auth: "authenticated",
          available: true,
          models: [{ id: modelId, name: shortName, shortName, isDefault: true }],
          modes: [{ mode: "auto", label: "Auto", allowed: true }],
        },
      ],
      favorites: [],
      selection: { instanceId, model: modelId, options: [], mode: "auto" },
      ceiling: "auto",
    });
    const makeProviders = (id: string, driver: string, used5h: number | null, used7d: number | null): ProvidersPage => ({
      descriptors: [],
      instances: [
        {
          id,
          driver,
          continuationFamily: driver === "acp" ? "acp:acp" : "claude",
          device: "Home (PC)",
          label: id,
          initials: driver === "acp" ? "GA" : "PC",
          enabled: true,
          used5h,
          used7d,
          health: { installed: true, auth: "authenticated" },
          source: "runner",
        },
      ],
    });

    let currentPicker = makePicker("acp", "acp", "gemini-4-neon", "Gemini 4 Neon");
    let currentProviders = makeProviders("acp", "acp", 50, 60);
    const client = {
      getPicker: vi.fn(() => Promise.resolve(currentPicker)),
      getProviders: vi.fn(() => Promise.resolve(currentProviders)),
    } as unknown as OpenSecondApiClient;

    const store = createWorkspaceStore({ demoMode: null });
    const baseState: OpenSecondState = store.getState().state!;
    store.setState({ connectionMode: "live", getClient: () => client, state: { ...baseState } });

    const { rerender } = renderWithProviders(<RuntimeCapsule roomId={1} isMac={false} variant="inline" />, store);
    await waitFor(() => expect(screen.getByTestId("room-runtime-capsule")).toHaveTextContent("Gemini 4 Neon"));
    expect(screen.queryByTestId("runtime-micro-meters")).not.toBeInTheDocument();

    resetPickerStore();
    resetProvidersStore();
    currentPicker = makePicker("primary", "claude", "claude-sonnet-5-5", "Sonnet 5.5");
    currentProviders = makeProviders("primary", "claude", 34, 48);
    store.setState({
      state: {
        ...baseState,
        roomTarget: { label: "Home PC", machine: "home-pc", online: true, own: true },
      },
    });
    rerender(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <RuntimeCapsule roomId={2} isMac={false} variant="inline" />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    await waitFor(() => expect(screen.getByTestId("runtime-micro-meters")).toBeInTheDocument());
    expect(screen.getByTestId("runtime-capsule-own")).toBeInTheDocument();

    // When usage values are missing or zero on Claude, no empty/stray usage bars should render next to the model name.
    resetPickerStore();
    resetProvidersStore();
    currentPicker = makePicker("primary", "claude", "claude-opus-5-5", "Opus 5.5");
    currentProviders = makeProviders("primary", "claude", null, null);
    rerender(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <RuntimeCapsule roomId={3} isMac={false} variant="inline" />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    await waitFor(() => expect(screen.getByText("Opus 5.5")).toBeInTheDocument());
    expect(screen.getByTestId("runtime-capsule-own")).toBeInTheDocument();
    expect(screen.queryByTestId("runtime-micro-meters")).not.toBeInTheDocument();

    resetPickerStore();
    resetProvidersStore();
    currentProviders = makeProviders("primary", "claude", 0, 0);
    rerender(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <RuntimeCapsule roomId={4} isMac={false} variant="inline" />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    await waitFor(() => expect(screen.getByText("Opus 5.5")).toBeInTheDocument());
    expect(screen.queryByTestId("runtime-micro-meters")).not.toBeInTheDocument();
  });
});

describe("EventBatch folding, rollup separation & MessageBubble footer", () => {
  it("renders EventBatch collapsed by default without pill borders and expands on click", () => {
    const rawEvent = [
      "- [messages] WhatsApp digest from team channel",
      "INTERNAL_PROMPT_HEADER: Do not quote verbatim.",
      "- [checkin] Morning status pulse",
    ].join("\n");

    render(<EventBatch text={rawEvent} noticer="Ember" ids={[11, 12]} />);

    const trigger = screen.getByRole("button", { name: "Ember noticed: 1 messages · 1 check-in" });
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(trigger.className).not.toContain("rounded-full");
    expect(screen.getByText("Ember noticed · 1 messages · 1 check-in")).toBeInTheDocument();
    expect(screen.queryByTestId("chat-event-batch-details")).not.toBeInTheDocument();
    expect(screen.queryByText(/INTERNAL_PROMPT_HEADER/)).not.toBeInTheDocument();

    fireEvent.click(trigger);
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    const details = screen.getByTestId("chat-event-batch-details");
    expect(details).toBeInTheDocument();
    expect(details.className).toContain("max-w-[520px]");
    expect(details.className).toContain("rounded-[12px]");
    expect(screen.getByText("WhatsApp digest from team channel")).toBeInTheDocument();
    expect(screen.getByText("Morning status pulse")).toBeInTheDocument();
    expect(screen.queryByText(/INTERNAL_PROMPT_HEADER/)).not.toBeInTheDocument();

    fireEvent.click(trigger);
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByTestId("chat-event-batch-details")).not.toBeInTheDocument();
  });

  it("folds consecutive events in MessageList, keeps rollups standalone, and highlights jumped event batches", () => {
    const messages: ChatMsg[] = [
      { id: 1, mine: false, event: true, time: "09:00", at: "2026-12-03T09:00:00Z", text: "- [messages] First item\nRaw detail" },
      { id: 2, mine: false, event: true, time: "09:01", at: "2026-12-03T09:01:00Z", text: "- [note] Second item" },
      {
        id: 3,
        mine: false,
        event: true,
        time: "09:02",
        at: "2026-12-03T09:02:00Z",
        text: "Completed storage migration cleanly.",
        rollup: { room: 42, task: 12, key: "E-12", title: "Migrate storage", trigger: "done" },
        refs: [{ kind: "thread", label: "E-12", task: 12, title: "Migrate storage", room: 42, trigger: "done" }],
      },
    ];

    const onClearJumpRequest = vi.fn();
    renderWithProviders(
      <MessageList
        roomId={1}
        roomName="OpenSecond"
        authorLabel="Ember"
        messages={messages}
        pinnedIds={new Set()}
        liveTurn={null}
        failedSends={[]}
        hasEarlier={false}
        loadingEarlier={false}
        jumpRequest={{ room: 1, messageId: 2, seq: 1 }}
        onClearJumpRequest={onClearJumpRequest}
        onLoadEarlier={vi.fn().mockResolvedValue(undefined)}
        onReply={vi.fn()}
        onJumpToMessage={vi.fn()}
        onPinToggle={vi.fn().mockResolvedValue(undefined)}
        onRetryFailed={vi.fn()}
        onDismissFailed={vi.fn()}
        onOpenReport={vi.fn()}
        onOpenTrace={vi.fn()}
        onNavigate={vi.fn()}
        onOpenExternal={vi.fn()}
        onConnectHut={vi.fn()}
        isMac={false}
      />,
    );

    const batch = screen.getByTestId("chat-event-batch");
    expect(batch).toHaveAttribute("data-event-ids", "1,2");
    expect(batch.className).toContain("ring-2");
    expect(screen.getByText("Ember noticed · 1 messages · 1 note")).toBeInTheDocument();
    expect(onClearJumpRequest).toHaveBeenCalledTimes(1);

    expect(screen.getByTestId("rollup-badge-3")).toHaveTextContent("Roll-up · E-12 · done");
    expect(screen.getByText("Completed storage migration cleanly.")).toBeInTheDocument();
  });

  it("folds the trace into a Worked for recap above the prose and keeps quiet time/copy/quote actions below", () => {
    const onOpenTrace = vi.fn();
    renderWithProviders(
      <MessageBubble
        message={{
          id: 501,
          mine: false,
          time: "09:15",
          text: "Assistant reply ready.",
          trace: { steps: 2, files: 1, added: 10, removed: 2, commands: 1 },
        }}
        authorLabel="Ember"
        isPinned={false}
        isHighlighted={false}
        onReply={vi.fn()}
        onJumpToMessage={vi.fn()}
        onPinToggle={vi.fn().mockResolvedValue(undefined)}
        onOpenReport={vi.fn()}
        onOpenTrace={onOpenTrace}
        onBranchAsTask={vi.fn()}
        onNavigate={vi.fn()}
        onOpenExternal={vi.fn()}
      />,
    );

    const footer = screen.getByTestId("message-footer-501");
    expect(footer).toHaveTextContent("09:15");
    expect(within(footer).getByRole("button", { name: "Copy message" })).toBeInTheDocument();
    expect(within(footer).getByRole("button", { name: "Quote in reply" })).toBeInTheDocument();
    expect(screen.queryByTestId("live-turn-phase")).toBeNull();

    // No duration is known here, so the recap counts steps; the trace sits inside it.
    const recap = screen.getByRole("button", { name: /Worked through 2 steps/ });
    expect(recap).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByTestId("message-trace-501")).toBeNull();
    fireEvent.click(recap);
    expect(recap).toHaveAttribute("aria-expanded", "true");
    const traceBtn = screen.getByTestId("message-trace-501");
    expect(screen.getByTestId("worked-recap-steps")).toHaveTextContent("Touched 1 file (+10 −2)");
    expect(Boolean(traceBtn.compareDocumentPosition(footer) & Node.DOCUMENT_POSITION_FOLLOWING)).toBe(true);

    fireEvent.click(traceBtn);
    expect(onOpenTrace).toHaveBeenCalledWith(501);
  });
});

describe("QueuedMessagesTray standalone", () => {
  it("calls callbacks cleanly for FIFO items", () => {
    const onRun = vi.fn().mockResolvedValue(undefined);
    const onCancel = vi.fn().mockResolvedValue(undefined);
    render(
      <ThemeProvider>
        <ToastProvider>
          <QueuedMessagesTray
            queued={[{ id: 7, text: "Verify queue item", at: "2026-12-03T06:00:00Z" }]}
            onRunNow={onRun}
            onCancel={onCancel}
            onEdit={vi.fn().mockResolvedValue(undefined)}
          />
        </ToastProvider>
      </ThemeProvider>,
    );
    fireEvent.click(screen.getByRole("button", { name: /Run now/i }));
    expect(onRun).toHaveBeenCalledWith(7);
  });

  it("edits a queued message inline from its whole text: Enter saves, Esc discards", async () => {
    const onEdit = vi.fn().mockResolvedValue(undefined);
    const long = `Also: ${"check every step of the launch plan. ".repeat(6)}`.trim();
    render(
      <ThemeProvider>
        <ToastProvider>
          <QueuedMessagesTray
            queued={[{ id: 7, text: "Also: check every step…", fullText: long, at: "2026-12-03T06:00:00Z" }]}
            onRunNow={vi.fn().mockResolvedValue(undefined)}
            onCancel={vi.fn().mockResolvedValue(undefined)}
            onEdit={onEdit}
          />
        </ToastProvider>
      </ThemeProvider>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Edit queued message 1" }));
    const editor = screen.getByRole("textbox", { name: "Edit queued message 1" });
    expect(editor).toHaveValue(long);
    expect(editor).toHaveFocus();
    expect(screen.queryByRole("button", { name: /Run now/i })).toBeNull();

    fireEvent.change(editor, { target: { value: "Never mind" } });
    fireEvent.keyDown(editor, { key: "Escape" });
    expect(onEdit).not.toHaveBeenCalled();
    expect(screen.queryByRole("textbox", { name: "Edit queued message 1" })).toBeNull();
    expect(screen.getByText("Also: check every step…")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Edit queued message 1" }));
    const again = screen.getByRole("textbox", { name: "Edit queued message 1" });
    expect(again).toHaveValue(long);
    fireEvent.change(again, { target: { value: "Ship on Thursday instead" } });
    fireEvent.keyDown(again, { key: "Enter" });
    expect(onEdit).toHaveBeenCalledWith(7, "Ship on Thursday instead");
    await waitFor(() => {
      expect(screen.queryByRole("textbox", { name: "Edit queued message 1" })).toBeNull();
    });
  });

  it("keeps the composer's draft and shows no queued bubble while a queued message is edited", async () => {
    const store = createWorkspaceStore({ demoMode: "queue" });
    renderWithProviders(<ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />, store);
    const queuedBefore = store.getState().queuedByRoom[1] ?? [];
    expect(queuedBefore.length).toBeGreaterThan(0);
    for (const item of queuedBefore) {
      expect(store.getState().roomMessages[1]?.some((m) => m.id === item.id) ?? false).toBe(false);
    }
    expect(screen.queryByText("Queued", { selector: "[data-testid^='queued-badge']" })).toBeNull();

    fireEvent.change(screen.getByTestId("composer-input"), { target: { value: "half-written thought" } });
    fireEvent.click(screen.getByRole("button", { name: "Edit queued message 1" }));
    const editor = screen.getByRole("textbox", { name: "Edit queued message 1" });
    fireEvent.change(editor, { target: { value: "Edited in the tray" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => {
      expect(store.getState().queuedByRoom[1]?.[0]?.fullText).toBe("Edited in the tray");
    });
    expect(store.getState().queuedByRoom[1]?.[0]?.text).toBe("Edited in the tray");
    expect(store.getState().drafts[1]).toBe("half-written thought");
    expect(screen.getByTestId("composer-input")).toHaveValue("half-written thought");
  });

  it("performs authoritative SSE v3 turn handoff cleanly with zero duplicate bubble and clears Stop button", async () => {
    const encoder = new TextEncoder();
    const ssePayload = [
      'event: delta\ndata: {"turn":21,"seq":1,"start":true,"text":"Streaming reply..."}\n\n',
      'event: chat_message\ndata: {"turn":21,"message":{"id":777,"mine":false,"text":"Committed reply.","time":"Now"}}\n\n',
      'event: turn_end\ndata: {"turn":21,"seq":2,"reason":"replied","messageId":777}\n\n',
    ].join("");

    const store = createWorkspaceStore({
      demoMode: null,
      fetchImpl: (input) => {
        const u = new URL(typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url);
        if (u.pathname === "/api/state") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                on: true,
                busy: false,
                unread: false,
                pending: 0,
                room: 1,
                rooms: [{ id: 1, name: "OpenSecond", unread: 0, needs: 0, busy: false, active: true }],
                chat: [{ id: 777, mine: false, text: "Committed reply.", time: "Now" }],
                earlier: false,
              }),
              { status: 200, headers: { "Content-Type": "application/json" } },
            ),
          );
        }
        if (u.pathname === "/api/live") {
          const stream = new ReadableStream({
            start(controller) {
              controller.enqueue(encoder.encode(ssePayload));
              controller.close();
            },
          });
          return Promise.resolve(new Response(stream, { status: 200, headers: { "Content-Type": "text/event-stream" } }));
        }
        if (u.pathname === "/api/theme") {
          return Promise.resolve(new Response(JSON.stringify({ error: "skip" }), { status: 404 }));
        }
        return Promise.resolve(
          new Response(JSON.stringify({ ok: true }), { status: 200, headers: { "Content-Type": "application/json" } }),
        );
      },
    });

    renderWithProviders(<ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />, store);
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990" });

    await waitFor(() => {
      const msgs = store.getState().roomMessages[1] ?? [];
      expect(msgs.filter((m) => m.id === 777)).toHaveLength(1);
    });
    expect(store.getState().liveTurn).toBeNull();
    expect(screen.queryByTestId("streaming-bubble")).not.toBeInTheDocument();
    expect(screen.queryByTestId("stop-turn-button")).not.toBeInTheDocument();
    store.getState().dispose();
  });

  it("opens unified ThreadPane when clicking inline task references in user/assistant bubbles and LiveTurnView", () => {
    const store = createWorkspaceStore({ demoMode: null });
    const baseState: OpenSecondState = store.getState().state!;
    const key204 = taskKey(204);
    const legacy305 = `${"OT-"}${305}`;

    store.setState({
      state: {
        ...baseState,
        issues: [
          ...(baseState.issues ?? []).filter((i) => i.id !== 204 && i.id !== 305),
          {
            id: 204,
            key: key204,
            title: "Verify SSE handoff",
            owner: "assistant",
            status: "working",
            priority: 1,
            today: true,
            updated: "",
          },
          {
            id: 305,
            key: legacy305,
            title: "Legacy follow-up",
            owner: "assistant",
            status: "todo",
            priority: 2,
            today: false,
            updated: "",
          },
        ],
      },
    });

    const onNavigate = vi.fn();
    const onOpenExternal = vi.fn();
    renderWithProviders(
      <div>
        <MessageBubble
          message={{ id: 801, mine: true, time: "09:20", text: `Please check **${key204}** before release.` }}
          authorLabel="Ember"
          isPinned={false}
          isHighlighted={false}
          onReply={vi.fn()}
          onJumpToMessage={vi.fn()}
          onPinToggle={vi.fn().mockResolvedValue(undefined)}
          onOpenReport={vi.fn()}
          onOpenTrace={vi.fn()}
          onNavigate={onNavigate}
          onOpenExternal={onOpenExternal}
        />
        <MessageBubble
          message={{ id: 802, mine: false, time: "09:21", text: `Done on ${key204} and queued ${legacy305}.` }}
          authorLabel="Ember"
          isPinned={false}
          isHighlighted={false}
          onReply={vi.fn()}
          onJumpToMessage={vi.fn()}
          onPinToggle={vi.fn().mockResolvedValue(undefined)}
          onOpenReport={vi.fn()}
          onOpenTrace={vi.fn()}
          onNavigate={onNavigate}
          onOpenExternal={onOpenExternal}
        />
        <MessageList
          roomId={1}
          roomName="OpenSecond"
          authorLabel="Ember"
          messages={[]}
          pinnedIds={new Set()}
          liveTurn={{ turn: 12, doing: "Working…", text: `Streaming progress on ${key204}` }}
          failedSends={[]}
          hasEarlier={false}
          loadingEarlier={false}
          jumpRequest={null}
          onClearJumpRequest={vi.fn()}
          onLoadEarlier={vi.fn().mockResolvedValue(undefined)}
          onReply={vi.fn()}
          onJumpToMessage={vi.fn()}
          onPinToggle={vi.fn().mockResolvedValue(undefined)}
          onRetryFailed={vi.fn()}
          onDismissFailed={vi.fn()}
          onOpenReport={vi.fn()}
          onOpenTrace={vi.fn()}
          onNavigate={onNavigate}
          onOpenExternal={onOpenExternal}
          onConnectHut={vi.fn()}
          isMac={false}
        />
      </div>,
      store,
      { reducedMotion: true },
    );

    const refs204 = screen.getAllByTestId("task-ref-204");
    expect(refs204).toHaveLength(3);
    for (const el of refs204) {
      expect(el).toHaveAttribute("title", "Verify SSE handoff");
      resetRoomSidebar();
      fireEvent.click(el);
      expect(roomSidebarStore.getState().open).toBe(true);
      expect(roomSidebarStore.getState().rooms[1]?.activeThreadId).toBe("task:204");
    }

    const ref305 = screen.getByTestId("task-ref-305");
    expect(ref305).toHaveAttribute("title", "Legacy follow-up");
    resetRoomSidebar();
    fireEvent.click(ref305);
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[1]?.activeThreadId).toBe("task:305");

    expect(onNavigate).not.toHaveBeenCalled();
    expect(onOpenExternal).not.toHaveBeenCalled();
  });

  it("renders Slack-style anchor thread pills under a Worked recap, and branches directly to task view", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    const onNavigate = vi.fn();
    renderWithProviders(
      <MessageBubble
        message={{
          id: 803,
          mine: false,
          time: "10:15",
          text: "Split this investigation into a task.",
          trace: { steps: 3, files: 2, added: 12, removed: 4, commands: 1 },
          threads: [
            {
              room: 44,
              task: 204,
              key: "E-204",
              title: "Verify SSE handoff",
              status: "working",
              planDone: 2,
              planTotal: 5,
              replies: 3,
              unread: 2,
            },
          ],
        }}
        authorLabel="Ember"
        isPinned={false}
        isHighlighted={false}
        onReply={vi.fn()}
        onJumpToMessage={vi.fn()}
        onPinToggle={vi.fn().mockResolvedValue(undefined)}
        onOpenReport={vi.fn()}
        onOpenTrace={vi.fn()}
        onNavigate={onNavigate}
        onOpenExternal={vi.fn()}
      />,
      store,
      { reducedMotion: true },
    );

    expect(screen.getByRole("button", { name: /Worked through 3 steps/ })).toBeInTheDocument();
    expect(screen.getByTestId("message-footer-803")).toHaveTextContent("10:15");

    const pill = screen.getByTestId("anchor-thread-204");
    expect(pill).toHaveTextContent("Verify SSE handoff");
    expect(pill).toHaveTextContent("2/5");
    expect(pill).toHaveTextContent("Open →");
    expect(pill).toHaveAccessibleName("Verify SSE handoff: Working, 2 of 5 steps. Open thread");
    expect(pill).not.toHaveTextContent("E-204");
    fireEvent.click(pill);
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[1]?.activeThreadId).toBe("task:204");
    expect(onNavigate).not.toHaveBeenCalled();

    // BranchTaskDialog live submit navigates to the created task view
    const liveStore = createWorkspaceStore({ demoMode: null });
    liveStore.setState({ connectionMode: "live", activeUrl: "http://localhost:8787" });
    vi.stubGlobal(
      "fetch",
      vi.fn((input: RequestInfo | URL) => {
        const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
        if (url.pathname === "/api/messages/88/branch") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                ok: true,
                task: 901,
                key: "E-901",
                room: 91,
                parent: 1,
                anchor: 88,
                thread: { room: 91, task: 901, key: "E-901", title: "Track API fix", status: "working", replies: 0 },
              }),
              { status: 200 },
            ),
          );
        }
        return Promise.resolve(new Response(JSON.stringify(liveStore.getState().state), { status: 200 }));
      }),
    );

    renderWithProviders(
      <BranchTaskDialog message={{ id: 88, mine: false, time: "10:20", text: "Track API fix" }} onClose={vi.fn()} />,
      liveStore,
    );
    fireEvent.click(screen.getByTestId("branch-task-submit"));
    await waitFor(() => {
      expect(roomSidebarStore.getState().open).toBe(true);
      expect(roomSidebarStore.getState().rooms[liveStore.getState().activeRoom]?.activeThreadId).toBe("task:901");
    });
  });
});
