import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { Composer } from "@/features/chat/Composer.tsx";
import { WorkspaceHeader } from "@/features/shell/WorkspaceHeader.tsx";
import { enableAgentsPluginForTest } from "@/plugins/agents/enableAgentsForTest.ts";
import { resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";

beforeEach(async () => {
  await enableAgentsPluginForTest();
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetDesktopKernelForTests();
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

describe("Channel header actions", () => {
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
    expect(store.getState().state!.rooms.find((r) => r.id === 3)!.agents).toEqual([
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
    expect(screen.queryByTestId("composer-mention-chips")).not.toBeInTheDocument();
    expect(screen.queryByTestId("composer-mention-chip")).not.toBeInTheDocument();
    expect(screen.getByTestId("composer-inline-mention")).toHaveTextContent("@Researcher");
  });
});
