import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { TeammatesPage } from "./TeammatesPage.tsx";
import { DEMO_TEAMMATES, liveTeammates, teammateIdFor } from "./teammatesModel.ts";

afterEach(() => {
  cleanup();
  localStorage.clear();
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

describe("Space-native Teammates page", () => {
  it("groups teammates by Space with calm rows and zero org-chart clutter", () => {
    renderPage();
    const list = screen.getByTestId("space-teammate-list");
    expect(within(list).getByTestId("space-group-1")).toBeInTheDocument();
    expect(within(list).getByTestId("teammate-row-main")).toBeInTheDocument();
    expect(within(list).getByTestId("teammate-row-proof")).toBeInTheDocument();
    expect(list).toHaveTextContent("Main assistant");
    expect(list).not.toHaveTextContent("Reports to Owner");
    expect(list).not.toHaveTextContent("TEAM HIERARCHY");
  });

  it("shows a calm minimal teammate profile with Chief-of-Staff adjust composer prefill", () => {
    const store = renderPage();
    fireEvent.click(screen.getByTestId("teammate-row-proof"));
    const profile = screen.getByTestId("teammate-profile");
    expect(within(profile).getByTestId("teammate-space-pill")).toBeInTheDocument();
    expect(within(profile).getByTestId("teammate-message-btn")).toBeInTheDocument();
    expect(within(profile).getByTestId("teammate-open-approvals")).toBeInTheDocument();
    expect(within(profile).getByTestId("teammate-open-limit")).toBeInTheDocument();
    expect(within(profile).getByTestId("teammate-open-advanced")).toBeInTheDocument();
    expect(profile).not.toHaveTextContent("System prompt");
    expect(profile).not.toHaveTextContent("Trusted senders");

    fireEvent.click(screen.getByTestId("teammate-adjust-btn"));
    expect(store.getState().drafts[1]).toBe("Adjust Proof: ");
    expect(store.getState().route).toEqual({ kind: "room", roomId: 1 });
  });

  it("leads + New teammate with asking the Chief of Staff and quiet manual/import links", () => {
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
});
