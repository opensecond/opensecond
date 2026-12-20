import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ChatMsg, MessageBlock, OnboardingStateResponse } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { ChatRoomView } from "@/features/chat/ChatRoomView.tsx";
import { MessageBubble } from "@/features/chat/MessageBubble.tsx";
import { clearFirstChat, isFirstChat, markFirstChat } from "@/features/onboarding/firstChat.ts";
import { WorkspaceSidebar } from "@/features/shell/WorkspaceSidebar.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";

type WorkspaceStore = ReturnType<typeof createWorkspaceStore>;

afterEach(() => {
  cleanup();
  window.localStorage.clear();
  vi.unstubAllGlobals();
});

function withProviders(node: ReactNode, store: WorkspaceStore) {
  return render(
    <ThemeProvider initialReducedMotion={true}>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{node}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
}

const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { "Content-Type": "application/json" } });

/** A live store on an empty main room that records pairing-code mints and renames. */
async function liveStore(calls: { mints: number; renames: unknown[] }) {
  const fetchImpl = vi.fn<typeof fetch>((input, init) => {
    const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url);
    const method = (init?.method ?? "GET").toUpperCase();
    if (url.pathname === "/api/state") {
      return Promise.resolve(
        json({
          room: 1,
          rooms: [{ id: 1, name: "OpenSecond", active: true, unread: 0, needs: 0, busy: false }],
          on: true,
          busy: false,
          chat: [],
          earlier: false,
        }),
      );
    }
    if (url.pathname === "/api/auth/pair/new" && method === "POST") {
      calls.mints += 1;
      return Promise.resolve(
        json({ ok: true, code: "PAIR-7311", expires: "2026-12-14T10:00:00Z", link: "opensecond://connect?code=PAIR-7311" }),
      );
    }
    if (url.pathname === "/api/ember/name" && method === "POST") {
      calls.renames.push(JSON.parse(typeof init?.body === "string" ? init.body : "null"));
      return Promise.resolve(json({ ok: true, name: "Juniper" }));
    }
    return Promise.resolve(json({}));
  });
  const store = createWorkspaceStore({ fetchImpl, demoMode: null });
  await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });
  return store;
}

describe("First Chat flag", () => {
  it("marks, reads and clears", () => {
    expect(isFirstChat()).toBe(false);
    markFirstChat();
    expect(isFirstChat()).toBe(true);
    clearFirstChat();
    expect(isFirstChat()).toBe(false);
  });
});

describe("First Chat conversational welcome", () => {
  it("only shows after onboarding: an ordinary empty room keeps its greeting", () => {
    const store = createWorkspaceStore({ demoMode: "ask" });
    withProviders(<ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />, store);
    expect(screen.getByTestId("ask-home-greeting")).toBeInTheDocument();
    expect(screen.queryByTestId("first-chat-welcome")).toBeNull();
    store.getState().dispose();
  });

  it("greets with a First steps checklist; dismiss ends it for good", async () => {
    markFirstChat();
    const store = createWorkspaceStore({ demoMode: "ask" });
    withProviders(<ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />, store);

    const welcome = await screen.findByTestId("first-chat-welcome");
    expect(welcome).toHaveTextContent("Hi, I'm ready.");
    expect(screen.getByTestId("first-steps")).toHaveTextContent("0 of 9 done");
    expect(screen.getByTestId("first-step-ai")).toHaveTextContent("Start ›");
    expect(screen.queryByTestId("ask-home-greeting")).toBeNull();
    expect(welcome).toContainElement(screen.getByTestId("eclipse-mark"));
    // The composer stays right there: setup is optional.
    expect(screen.getByRole("textbox", { name: /Message/ })).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("first-chat-dismiss"));
    expect(screen.queryByTestId("first-chat-welcome")).toBeNull();
    expect(screen.getByTestId("ask-home-greeting")).toBeInTheDocument();
    expect(isFirstChat()).toBe(false);
    store.getState().dispose();
  });

  it("Connect your apps answers inline with the everyday apps and counts the step", async () => {
    markFirstChat("Claude");
    const store = createWorkspaceStore({ demoMode: "ask" });
    withProviders(<ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />, store);
    fireEvent.click(await screen.findByTestId("first-step-apps"));
    const apps = screen.getByTestId("first-chat-apps");
    for (const name of ["Gmail", "Google Calendar", "Slack", "Notion"]) expect(apps).toHaveTextContent(name);
    expect(apps).toHaveTextContent("First steps · 2 of 9");
    expect(screen.getByTestId("first-step-apps")).toHaveAttribute("data-done", "true");
    fireEvent.click(screen.getByTestId("first-chat-connect-gmail"));
    expect(store.getState().route).toEqual({ kind: "connections" });
    store.getState().dispose();
  });

  it("Give me a first task explains tasks and puts the cursor in the composer", async () => {
    markFirstChat();
    const store = createWorkspaceStore({ demoMode: "ask" });
    withProviders(<ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />, store);
    fireEvent.click(await screen.findByTestId("first-step-task"));
    expect(screen.getByTestId("first-chat-task")).toHaveTextContent("How tasks work");
    expect(screen.getByRole("textbox", { name: /Message/ })).toHaveFocus();
    store.getState().dispose();
  });

  it("Get the phone app mints a real pairing code and shows its QR", async () => {
    markFirstChat();
    const calls = { mints: 0, renames: [] as unknown[] };
    const store = await liveStore(calls);
    withProviders(<ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />, store);
    fireEvent.click(await screen.findByTestId("first-step-phone"));
    expect(await screen.findByTestId("first-chat-pair-code")).toHaveTextContent("PAIR-7311");
    expect(calls.mints).toBe(1);
    store.getState().dispose();
  });

  it("names the AI onboarding connected at the top of the welcome", async () => {
    markFirstChat("Claude Code");
    const store = await liveStore({ mints: 0, renames: [] });
    withProviders(<ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />, store);
    expect(await screen.findByTestId("first-chat-brain")).toHaveTextContent("Hi, I'm ready. Claude Code is connected.");
    expect(screen.getByTestId("first-step-ai")).toHaveAttribute("data-done", "true");
    fireEvent.click(screen.getByTestId("first-chat-dismiss"));
    expect(window.localStorage.getItem("opensecond.firstChat.brain")).toBeNull();
    store.getState().dispose();
  });

  it("ends once the main room has a message", async () => {
    markFirstChat();
    const store = createWorkspaceStore({ demoMode: "approval" });
    withProviders(<ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />, store);
    await waitFor(() => expect(isFirstChat()).toBe(false));
    expect(screen.queryByTestId("first-chat-welcome")).toBeNull();
    store.getState().dispose();
  });

  it("pairs FirstChatWelcome with the minimal first-run sidebar and restores full sidebar on dismiss", async () => {
    markFirstChat();
    const store = createWorkspaceStore({ demoMode: "ask" });
    withProviders(
      <>
        <WorkspaceSidebar isMac={false} />
        <ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />
      </>,
      store,
    );

    expect(await screen.findByTestId("first-chat-welcome")).toBeInTheDocument();
    const sidebar = screen.getByTestId("workspace-sidebar");
    expect(sidebar).toHaveAttribute("data-sidebar-stage", "new");
    // No Needs you entry: what waits shows on the assistant's own row and in its chat's greeting strip.
    expect(screen.queryByTestId("sidebar-nav-needs")).not.toBeInTheDocument();
    expect(screen.getByTestId("sidebar-nav-home")).toHaveTextContent(/^OpenSecond/);
    expect(screen.getByTestId("sidebar-nav-home-subtitle")).toHaveTextContent(/^\d+ waiting for your yes$/);
    expect(screen.getByTestId("sidebar-nav-home-review")).toHaveAccessibleName(/^Review \d+ waiting for your yes$/);
    expect(screen.getByTestId("sidebar-nav-main-channel")).toHaveTextContent(/^#Main$/);
    expect(screen.getByTestId("sidebar-nav-search")).toHaveTextContent("Search");
    expect(screen.getByTestId("sidebar-nav-connections")).toHaveTextContent("Apps1");
    expect(screen.getByTestId("sidebar-nav-settings")).toBeInTheDocument();
    expect(screen.queryByTestId("sidebar-channels-section")).not.toBeInTheDocument();
    expect(screen.queryByTestId("sidebar-agents-section")).not.toBeInTheDocument();
    expect(screen.queryByTestId("sidebar-external-section")).not.toBeInTheDocument();
    expect(screen.queryByTestId("sidebar-starred-section")).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("first-chat-dismiss"));
    await waitFor(() => expect(sidebar).toHaveAttribute("data-sidebar-stage", "active"));
    expect(screen.getByTestId("sidebar-channels-section")).toBeInTheDocument();
    store.getState().dispose();
  });
});

function sampleOnboardingState(overrides: Partial<OnboardingStateResponse> = {}): OnboardingStateResponse {
  return {
    stage: "new",
    doneCount: 1,
    totalCount: 9,
    requiredDoneCount: 1,
    requiredTotalCount: 7,
    nextStepId: "connect_apps",
    dismissed: false,
    completed: false,
    steps: [
      {
        id: "connect_ai",
        title: "Connect AI",
        summary: "Pick an AI",
        optional: false,
        status: "done",
        liveDone: true,
        detail: "Claude ready",
        canAck: false,
      },
      {
        id: "connect_apps",
        title: "Connect your apps",
        summary: "Link tools",
        optional: false,
        status: "todo",
        liveDone: false,
        detail: "0 connected",
        canAck: false,
      },
      {
        id: "first_task",
        title: "Run your first task",
        summary: "Delegate a task",
        optional: false,
        status: "todo",
        liveDone: false,
        detail: "No tasks yet",
        canAck: false,
      },
      {
        id: "meet_agents",
        title: "Meet your agents",
        summary: "Specialized helpers",
        optional: false,
        status: "todo",
        liveDone: false,
        detail: "Not reviewed",
        canAck: true,
      },
      {
        id: "memory",
        title: "Teach your memory",
        summary: "Facts and rules",
        optional: false,
        status: "todo",
        liveDone: false,
        detail: "0 facts",
        canAck: true,
      },
      {
        id: "hosting_devices",
        title: "Hosting & devices",
        summary: "Where OpenSecond runs",
        optional: false,
        status: "todo",
        liveDone: false,
        detail: "Local",
        canAck: true,
      },
      {
        id: "phone_app",
        title: "Get the phone app",
        summary: "Pair mobile",
        optional: false,
        status: "todo",
        liveDone: false,
        detail: "Not paired",
        canAck: false,
      },
      {
        id: "spaces",
        title: "Create a Space",
        summary: "Separate contexts",
        optional: true,
        status: "todo",
        liveDone: false,
        detail: "1 space",
        canAck: false,
      },
      {
        id: "goals",
        title: "Set a goal",
        summary: "Track outcomes",
        optional: true,
        status: "todo",
        liveDone: false,
        detail: "0 goals",
        canAck: false,
      },
    ],
    ...overrides,
  };
}

describe("Live onboarding plugin & MessageBlock cards", () => {
  it("seeds # Main on live empty room and handles open, ack, skip, reset, dismiss, and SSE updates", async () => {
    let state = sampleOnboardingState();
    const actions: Array<{ path: string; body?: unknown }> = [];
    const fetchImpl = vi.fn<typeof fetch>((input, init) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url);
      const method = (init?.method ?? "GET").toUpperCase();
      if (url.pathname === "/api/state") {
        return Promise.resolve(
          json({
            room: 1,
            rooms: [{ id: 1, name: "OpenSecond", active: true, unread: 0, needs: 0, busy: false }],
            on: true,
            busy: false,
            chat: [],
            earlier: false,
          }),
        );
      }
      if (url.pathname === "/api/onboarding" && method === "GET") {
        return Promise.resolve(json(state));
      }
      if (url.pathname === "/api/onboarding/seed" && method === "POST") {
        actions.push({ path: url.pathname });
        state = sampleOnboardingState({ firstChatSeededAt: "2026-12-20T10:00:00Z" });
        const seededMsg: ChatMsg = {
          id: 101,
          mine: false,
          text: "Welcome to OpenSecond.",
          time: "10:00",
          blocks: [{ kind: "first_steps", payload: state }],
        };
        return Promise.resolve(json({ seeded: true, message: seededMsg, state }));
      }
      if (url.pathname === "/api/onboarding/steps/meet_agents" && method === "POST") {
        const body = JSON.parse(typeof init?.body === "string" ? init.body : "{}") as { action: string };
        actions.push({ path: url.pathname, body });
        state = sampleOnboardingState({
          doneCount: 2,
          requiredDoneCount: 2,
          firstChatSeededAt: "2026-12-20T10:00:00Z",
          steps: state.steps.map((s) => (s.id === "meet_agents" ? { ...s, status: "done" } : s)),
        });
        return Promise.resolve(json(state));
      }
      if (url.pathname === "/api/onboarding/steps/goals" && method === "POST") {
        const body = JSON.parse(typeof init?.body === "string" ? init.body : "{}") as { action: string };
        actions.push({ path: url.pathname, body });
        const nextStatus = body.action === "skip" ? "skipped" : "todo";
        state = sampleOnboardingState({
          firstChatSeededAt: "2026-12-20T10:00:00Z",
          steps: state.steps.map((s) => (s.id === "goals" ? { ...s, status: nextStatus } : s)),
        });
        return Promise.resolve(json(state));
      }
      if (url.pathname === "/api/onboarding/steps/connect_apps/open" && method === "POST") {
        actions.push({ path: url.pathname });
        return Promise.resolve(
          json({
            stepId: "connect_apps",
            mode: "instant_block",
            userMessage: { id: 102, mine: true, text: "Connect my apps", time: "10:01" },
            assistantMessage: {
              id: 103,
              mine: false,
              text: "Here are the featured connectors.",
              time: "10:01",
              blocks: [
                {
                  kind: "connect_apps",
                  payload: {
                    connectedCount: 0,
                    catalogTotalCount: 16,
                    featured: [{ id: "gmail", title: "Gmail", description: "Email inbox", connected: false }],
                    browseRoute: "/connections",
                  },
                },
              ],
            },
            state,
          }),
        );
      }
      if (url.pathname === "/api/onboarding/dismiss" && method === "POST") {
        actions.push({ path: url.pathname });
        state = sampleOnboardingState({ dismissed: true, firstChatSeededAt: "2026-12-20T10:00:00Z" });
        return Promise.resolve(json(state));
      }
      return Promise.resolve(json({}));
    });
    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });
    withProviders(<ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />, store);

    expect(await screen.findByTestId("message-block-first-steps")).toBeInTheDocument();
    expect(screen.getByTestId("message-block-first-steps")).toHaveTextContent("1 of 9 done");

    fireEvent.click(screen.getByTestId("block-step-ack-meet_agents"));
    await waitFor(() => expect(screen.getByTestId("block-first-step-meet_agents")).toHaveAttribute("data-status", "done"));

    fireEvent.click(screen.getByTestId("block-step-skip-goals"));
    await waitFor(() => expect(screen.getByTestId("block-first-step-goals")).toHaveAttribute("data-status", "skipped"));

    fireEvent.click(screen.getByTestId("block-step-reset-goals"));
    await waitFor(() => expect(screen.getByTestId("block-first-step-goals")).toHaveAttribute("data-status", "todo"));

    fireEvent.click(screen.getByTestId("block-first-step-connect_apps").querySelector("button")!);
    expect(await screen.findByTestId("message-block-connect-apps")).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("block-first-steps-dismiss"));
    await waitFor(() => expect(actions.some((a) => a.path === "/api/onboarding/dismiss")).toBe(true));

    // SSE onboarding_changed updates counts in live state immediately
    store.getState().applyOnboardingChanged({
      stage: "active",
      doneCount: 4,
      totalCount: 9,
      requiredDoneCount: 4,
      requiredTotalCount: 7,
      nextStepId: "phone_app",
      dismissed: true,
      completed: false,
      emittedAt: "2026-12-20T10:05:00Z",
    });
    await waitFor(() => expect(screen.getByTestId("message-block-first-steps")).toHaveTextContent("4 of 9 done"));
    store.getState().dispose();
  });

  it("renders all 7 MessageBlock variants inside MessageBubble and ignores unknown kinds cleanly", async () => {
    const blocks: MessageBlock[] = [
      { kind: "first_steps", payload: sampleOnboardingState() },
      {
        kind: "connect_apps",
        payload: {
          connectedCount: 1,
          catalogTotalCount: 18,
          featured: [{ id: "gmail", title: "Gmail", description: "Inbox", connected: true }],
          browseRoute: "/connections",
        },
      },
      {
        kind: "agents_intro",
        payload: {
          customAgentsCount: 2,
          acknowledged: false,
          highlights: ["Focused roles"],
          examples: [{ name: "Researcher", role: "Research", summary: "Reads docs and summarizes" }],
        },
      },
      {
        kind: "memory_intro",
        payload: {
          factsCount: 3,
          rulesCount: 2,
          acknowledged: true,
          layers: [{ title: "Personal facts", summary: "Preferences you confirm" }],
        },
      },
      {
        kind: "hosting_choices",
        payload: {
          currentMode: "local",
          workspaceRole: "primary",
          pairedDevicesCount: 1,
          pairedMachinesCount: 1,
          remoteReachable: false,
          options: [{ mode: "local", title: "This computer", summary: "Private local runtime", current: true, available: true }],
        },
      },
      {
        kind: "phone_pair_qr",
        payload: { mobilePaired: false, code: "PAIR-9988", link: "opensecond://connect?code=PAIR-9988", note: "Scan with mobile app" },
      },
      {
        kind: "how_tasks_work",
        payload: { taskId: 42, taskTitle: "Draft brief", pillars: [{ title: "Background", summary: "Keeps working automatically" }] },
      },
      { kind: "future_unknown_block", payload: { raw: true } },
    ];
    const msg: ChatMsg = { id: 50, mine: false, text: "Interactive overview", time: "10:15", blocks };
    const store = createWorkspaceStore({ demoMode: "preview" });
    withProviders(
      <MessageBubble
        message={msg}
        authorLabel="OpenSecond"
        isPinned={false}
        isHighlighted={false}
        onReply={vi.fn()}
        onJumpToMessage={vi.fn()}
        onPinToggle={() => Promise.resolve()}
        onOpenReport={vi.fn()}
        onOpenTrace={vi.fn()}
        onNavigate={vi.fn()}
        onOpenExternal={vi.fn()}
        roomId={1}
      />,
      store,
    );

    expect(await screen.findByTestId("message-block-first-steps")).toBeInTheDocument();
    expect(screen.getByTestId("message-block-connect-apps")).toHaveTextContent("Gmail");
    expect(screen.getByTestId("message-block-agents-intro")).toHaveTextContent("Researcher");
    expect(screen.getByTestId("message-block-memory-intro")).toHaveTextContent("3 facts · 2 rules");
    expect(screen.getByTestId("message-block-hosting-choices")).toHaveTextContent("This computer");
    expect(screen.getByTestId("block-phone-pair-code")).toHaveTextContent("PAIR-9988");
    expect(screen.getByTestId("message-block-how-tasks-work")).toHaveTextContent("Draft brief");
    expect(screen.getByText("Interactive overview")).toBeInTheDocument();
    store.getState().dispose();
  });
});
