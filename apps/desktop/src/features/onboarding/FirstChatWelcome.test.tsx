import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { ChatRoomView } from "@/features/chat/ChatRoomView.tsx";
import { clearFirstChat, isFirstChat, markFirstChat } from "@/features/onboarding/firstChat.ts";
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
});
