import { cleanup, fireEvent, render, renderHook, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { Composer } from "@/features/chat/Composer.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { resetTeammateChatContexts, setTeammateChatContext, useTeammateChatContext } from "./teammateChatContext.ts";
import { TeammatesPage } from "./TeammatesPage.tsx";
import { DEMO_TEAMMATES, liveTeammates, teammateIdFor } from "./teammatesModel.ts";

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetTeammateChatContexts();
});

function renderPage() {
  const store = createWorkspaceStore({ demoMode: "preview" });
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <TeammatesPage />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

describe("teammates model", () => {
  it("puts the Lead first, then each teammate with its waiting ask and chat count", () => {
    const cards = liveTeammates({
      emberName: { name: "OpenSecond", custom: false, at: null },
      rooms: [
        { id: 1, name: "OpenSecond", unread: 0, needs: 0, busy: false, active: true },
        { id: 12, name: "Scout", unread: 0, needs: 1, busy: false, active: true, ask: "Book SEA → YYZ for $248?" },
      ],
      agents: [{ id: "scout", name: "Scout", principal: "Alex", room: 12, enabled: true, pendingApprovals: 1 }],
    } as never);
    expect(cards.map((c) => c.id)).toEqual(["main", "scout"]);
    expect(cards[0]).toMatchObject({ name: "OpenSecond", role: "lead", status: { tone: "quiet", text: "All quiet today" } });
    expect(cards[1]).toMatchObject({ role: "scout", status: { tone: "sun", text: "Book SEA → YYZ for $248?" }, footer: "1 chat" });
  });

  it("keeps the frame's own roster for the demo and makes ids from names", () => {
    expect(DEMO_TEAMMATES.map((t) => t.name)).toContain("Scout");
    expect(teammateIdFor("  Seattle Rentals! ")).toBe("seattle-rentals");
  });
});

describe("Space-native W11.4 Teammates page", () => {
  it("renders editorial Your teammates heading, Space groups, and dashed 1-click Ask-Chief bar", () => {
    const store = renderPage();
    const list = screen.getByTestId("space-teammate-list");
    expect(list).toHaveTextContent("Your teammates");
    expect(within(list).getByTestId("space-group-1")).toBeInTheDocument();
    expect(within(list).getByTestId("teammate-row-main")).toBeInTheDocument();
    expect(within(list).getByTestId("teammate-row-proof")).toBeInTheDocument();
    expect(list).toHaveTextContent("Main assistant");
    expect(list).not.toHaveTextContent("Reports to Owner");
    expect(list).not.toHaveTextContent("TEAM HIERARCHY");

    fireEvent.click(screen.getByTestId("space-teammates-ask-new"));
    expect(store.getState().drafts[1]).toBe("Create a new teammate in Personal: ");
    expect(store.getState().route).toEqual({ kind: "room", roomId: 1 });
    const { result } = renderHook(() => useTeammateChatContext(1));
    expect(result.current).toEqual({ kind: "create", spaceName: "Personal" });
  });

  it("shows calm profile with waiting banner, footer whisper, and Ask-Chief adjust context", () => {
    const store = renderPage();
    fireEvent.click(screen.getByTestId("teammate-row-proof"));
    const profile = screen.getByTestId("teammate-profile");
    expect(within(profile).getByTestId("teammate-space-pill")).toBeInTheDocument();
    expect(within(profile).getByTestId("teammate-message-btn")).toBeInTheDocument();
    expect(within(profile).getByTestId("teammate-open-approvals")).toBeInTheDocument();
    expect(within(profile).getByTestId("teammate-open-limit")).toBeInTheDocument();
    expect(within(profile).getByTestId("teammate-open-advanced")).toBeInTheDocument();
    expect(profile).toHaveTextContent(/Prefer plain English\? Just ask .* to change how Proof works\./);
    expect(profile).not.toHaveTextContent("System prompt");
    expect(profile).not.toHaveTextContent("Trusted senders");

    fireEvent.click(screen.getByTestId("teammate-adjust-btn"));
    expect(store.getState().drafts[1]).toBe("Adjust Proof: ");
    expect(store.getState().route).toEqual({ kind: "room", roomId: 1 });
    const { result } = renderHook(() => useTeammateChatContext(1));
    expect(result.current).toEqual({ kind: "adjust", agentId: "proof", agentName: "Proof", spaceName: "Personal" });
  });

  it("opens NewTeammatePanel from header New teammate button for ask/manual/import", () => {
    const store = renderPage();
    fireEvent.click(screen.getByTestId("space-teammates-new"));
    expect(screen.getByTestId("new-teammate-panel")).toBeInTheDocument();
    expect(screen.getByTestId("new-teammate-manual-toggle")).toBeInTheDocument();
    expect(screen.getByTestId("new-teammate-import")).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("new-teammate-ask-chief"));
    expect(store.getState().drafts[1]).toBe("Create a new teammate in Personal: ");
    expect(store.getState().route).toEqual({ kind: "room", roomId: 1 });
  });

  it("supports manual teammate creation and Import", () => {
    const store = renderPage();
    fireEvent.click(screen.getByTestId("teammates-import"));
    expect(store.getState().teammateImport).toEqual({ code: "" });

    fireEvent.click(screen.getByTestId("space-teammates-new"));
    fireEvent.click(screen.getByTestId("new-teammate-manual-toggle"));
    fireEvent.change(screen.getByPlaceholderText("e.g. Scout"), { target: { value: "Nest" } });
    fireEvent.change(screen.getByPlaceholderText("What should they handle?"), { target: { value: "Watches Seattle rentals." } });
    fireEvent.click(screen.getByRole("button", { name: "Create" }));
    expect(screen.getByTestId("teammate-row-nest")).toHaveTextContent("Watches Seattle rentals.");
  });

  it("shows and clears W11.3 teammate context bar and placeholder inside Composer", () => {
    const store = createWorkspaceStore({ demoMode: "preview" });
    setTeammateChatContext(1, { kind: "adjust", agentId: "proof", agentName: "Proof", spaceName: "Personal" });
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <Composer roomId={1} roomName="Ember" isWorking={false} voiceSupported={false} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId("composer-teammate-context")).toHaveTextContent("Adjusting");
    expect(screen.getByTestId("composer-teammate-context")).toHaveTextContent("Proof");
    expect(screen.getByTestId("composer-teammate-context")).toHaveTextContent("Personal");
    expect(screen.getByTestId("composer-input")).toHaveAttribute("placeholder", "Tell Ember what to adjust…");

    fireEvent.click(screen.getByTestId("composer-teammate-context-dismiss"));
    expect(screen.queryByTestId("composer-teammate-context")).not.toBeInTheDocument();
  });
});
