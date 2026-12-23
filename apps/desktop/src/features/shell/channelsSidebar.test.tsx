import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { Composer } from "@/features/chat/Composer.tsx";
import { WorkspaceHeader } from "@/features/shell/WorkspaceHeader.tsx";
import { WorkspaceSidebar } from "@/features/shell/WorkspaceSidebar.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";

afterEach(() => {
  cleanup();
  localStorage.clear();
});

function renderWithStore(node: React.ReactNode) {
  const store = createWorkspaceStore({ demoMode: "preview" });
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{node}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

describe("Slack-style Channels sidebar", () => {
  it("shows Starred, External, the Agents, then Channels with # and lock and bold unread, then the Agents", () => {
    renderWithStore(<WorkspaceSidebar isMac={false} />);
    const starred = screen.getByTestId("sidebar-starred-section");
    expect(within(starred).getByText("Desktop Shell")).toBeInTheDocument();
    expect(within(screen.getByTestId("sidebar-external-section")).getByText("Lina Haddad")).toBeInTheDocument();
    expect(screen.getByTestId("sidebar-add-external")).toHaveAccessibleName("Add external people");

    const channels = screen.getByTestId("sidebar-channels-section");
    const names = within(channels)
      .getAllByRole("button")
      .map((b) => b.getAttribute("data-testid"))
      .filter((id): id is string => Boolean(id?.startsWith("sidebar-room-") && !id.endsWith("-review")));
    expect(names).toEqual(["sidebar-room-3", "sidebar-room-2", "sidebar-room-7", "sidebar-room-4", "sidebar-room-6"]);
    expect(screen.getByTestId("sidebar-room-2")).toHaveAttribute("data-visibility", "public");
    expect(screen.getByTestId("sidebar-room-4")).toHaveAttribute("data-visibility", "private");
    expect(screen.getByTestId("sidebar-room-6")).toHaveAttribute("data-unread", "true");
    expect(screen.getByTestId("sidebar-room-3")).not.toHaveAttribute("data-unread");

    const agents = screen.getByTestId("sidebar-agents-section");
    expect(within(agents).getByTestId("sidebar-nav-home")).toHaveTextContent("Your assistant");
    expect(within(agents).getByText("Researcher")).toBeInTheDocument();
  });

  it("filters Channels as you type and Esc clears it; folds the section", async () => {
    renderWithStore(<WorkspaceSidebar isMac={false} />);
    fireEvent.click(screen.getByTestId("sidebar-channel-menu"));
    fireEvent.click(await screen.findByRole("menuitem", { name: /Filter channels/ }));
    const field = screen.getByLabelText("Filter channels by name");
    fireEvent.change(field, { target: { value: "launch" } });
    expect(within(screen.getByTestId("sidebar-channels-section")).queryByTestId("sidebar-room-3")).not.toBeInTheDocument();
    expect(screen.getByTestId("sidebar-room-7")).toBeInTheDocument();
    fireEvent.keyDown(field, { key: "Escape" });
    expect(screen.queryByLabelText("Filter channels by name")).not.toBeInTheDocument();
    expect(screen.getByTestId("sidebar-room-3")).toBeInTheDocument();

    fireEvent.click(within(screen.getByTestId("sidebar-channels-heading")).getByRole("button", { name: "Channels" }));
    expect(screen.queryByTestId("sidebar-room-3")).not.toBeInTheDocument();
  });

  it("creates a private Channel with its Agents and opens it", async () => {
    const store = renderWithStore(<WorkspaceSidebar isMac={false} />);
    fireEvent.click(screen.getByTestId("sidebar-channel-create"));
    fireEvent.change(screen.getByLabelText("Channel name"), { target: { value: "Release Plan" } });
    fireEvent.click(screen.getByTestId("create-channel-confirm"));
    await screen.findByText("release-plan");
    const made = store.getState().state!.rooms!.find((r) => r.name === "release-plan")!;
    expect(made).toMatchObject({ visibility: "private", agents: [{ agent: "main", mode: "active" }] });
    expect(store.getState().activeRoom).toBe(made.id);
  });

  it("stars from the header and changes an Agent's mode in the roster", () => {
    const store = renderWithStore(<WorkspaceHeader isMac={false} />);
    act(() => store.getState().selectRoom(3));
    expect(screen.queryByTestId("room-star-toggle")).not.toBeInTheDocument();
    fireEvent.click(screen.getByTestId("room-actions-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Star" }));
    expect(store.getState().state!.starred).toContain(3);

    fireEvent.click(screen.getByTestId("room-roster-pill"));
    const roster = screen.getByTestId("room-roster");
    fireEvent.click(within(within(roster).getByTestId("roster-agent-main")).getByRole("radio", { name: "Smart" }));
    expect(within(roster).getByTestId("roster-agent-main")).toHaveTextContent("Answers when relevant");
    expect(store.getState().state!.rooms!.find((r) => r.id === 3)!.agents).toEqual([
      expect.objectContaining({ agent: "main", mode: "listen" }),
    ]);
  });
});

describe("Channel header roster pill", () => {
  it("stacks the cast faces with no ring each, and marks work once with a quiet dot", () => {
    const store = renderWithStore(<WorkspaceHeader isMac={false} />);
    act(() => store.getState().selectRoom(3));
    act(() =>
      store.setState((s) => ({
        state: s.state && {
          ...s.state,
          rooms: s.state.rooms?.map((r) =>
            r.id === 3
              ? {
                  ...r,
                  agents: [
                    { agent: "main", mode: "active" as const, lanePolicy: "per_channel" as const, role: "member" as const },
                    {
                      agent: "analyst",
                      name: "Research Analyst",
                      mode: "active" as const,
                      lanePolicy: "per_channel" as const,
                      role: "member" as const,
                    },
                  ],
                  working: ["main", "analyst"],
                }
              : r,
          ),
        },
      })),
    );
    const pill = screen.getByTestId("room-roster-pill");
    expect(pill).toHaveAttribute("data-working", "true");
    expect(within(pill).getByTestId("room-roster-pill-working")).toBeInTheDocument();
    expect(pill.querySelector('[data-slot="agent-ring"]')).toBeNull();
    expect(pill).toHaveAccessibleName(/Research Analyst/);
    expect(within(pill).getByTestId("header-cast-stack").children).toHaveLength(1);

    // In the open roster each Agent has its own row, so its ring breathes there.
    fireEvent.click(pill);
    const row = screen.getByTestId("roster-agent-analyst");
    expect(row).toHaveAttribute("data-working", "true");
    expect(row.querySelector('[data-slot="agent-ring"]')).not.toBeNull();
  });
});

describe("@mention in the composer", () => {
  it("offers the Channel's Agents first and inserts the one picked", () => {
    const store = renderWithStore(<Composer roomId={2} roomName="Desktop Shell" isWorking={false} voiceSupported={false} />);
    const input =
      screen.getByTestId<HTMLTextAreaElement>("composer-input").querySelector("textarea") ?? screen.getByLabelText("Message Desktop Shell");
    fireEvent.change(input, { target: { value: "hey @Res", selectionStart: 8 } });
    const list = screen.getByTestId("mention-typeahead");
    expect(within(list).getByTestId("mention-option-a-researcher")).toHaveTextContent("Researcher");
    fireEvent.keyDown(input, { key: "Enter" });
    expect(store.getState().drafts[2]).toBe("hey @Researcher ");
    expect(screen.queryByTestId("mention-typeahead")).not.toBeInTheDocument();
    expect(screen.getByTestId("composer-mention-chip")).toHaveTextContent("@Researcher");
  });
});
