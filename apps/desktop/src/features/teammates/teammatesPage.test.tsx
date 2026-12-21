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

describe("Teammates page", () => {
  it("lists the workspace's teammates and opens each one's setup", () => {
    const store = renderPage();
    const roster = screen.getByTestId("teammates-roster");
    expect(within(roster).getByTestId("teammate-card-main")).toBeInTheDocument();
    expect(within(roster).getByTestId("teammate-card-proof")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("teammate-setup-proof"));
    expect(store.getState().route).toMatchObject({ kind: "settings", pane: "agents", agentId: "proof" });
  });

  it("Import opens the Import teammate window", () => {
    const store = renderPage();
    fireEvent.click(screen.getByTestId("teammates-import"));
    expect(store.getState().teammateImport).toEqual({ code: "" });
  });

  it("adds a described teammate, and a template fills the description", () => {
    renderPage();
    expect(screen.queryByTestId("add-teammate-description")).not.toBeInTheDocument();
    fireEvent.click(screen.getByTestId("teammates-new-card"));

    fireEvent.click(screen.getByTestId("add-teammate-tab-template"));
    fireEvent.click(screen.getByTestId("teammate-template-guard"));
    fireEvent.click(screen.getByTestId("add-teammate-tab-describe"));
    expect(screen.getByTestId<HTMLTextAreaElement>("add-teammate-description").value).not.toBe("");
    expect(screen.getByTestId("teammate-draft-name")).toHaveValue("Guard");
    fireEvent.change(screen.getByTestId("teammate-draft-name"), { target: { value: "" } });

    fireEvent.change(screen.getByTestId("add-teammate-description"), { target: { value: "Watches Seattle rentals under $2,400." } });
    expect(screen.getByTestId("add-teammate-yes")).toBeDisabled();
    fireEvent.change(screen.getByTestId("teammate-draft-name"), { target: { value: "Nest" } });
    fireEvent.click(screen.getByTestId("add-teammate-yes"));
    expect(screen.getByTestId("teammate-card-nest")).toHaveTextContent("Watches Seattle rentals under $2,400.");
    expect(screen.queryByTestId("add-teammate-description")).not.toBeInTheDocument();
  });

  it("imports a teammate from a pasted code", () => {
    const store = renderPage();
    fireEvent.click(screen.getByTestId("teammates-new"));
    fireEvent.click(screen.getByTestId("add-teammate-tab-import"));
    fireEvent.change(screen.getByTestId("add-teammate-code"), { target: { value: "rentals-watcher" } });
    fireEvent.click(screen.getByTestId("add-teammate-import"));
    expect(store.getState().teammateImport?.code).toBeTruthy();
  });
});
