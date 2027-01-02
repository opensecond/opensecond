import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, ToastProvider, mentionTagColor } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { enableAgentsPluginForTest } from "@/plugins/agents/enableAgentsForTest.ts";
import { resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { Composer } from "./Composer.tsx";
import { MessageBubble } from "./MessageBubble.tsx";
import { FSI, NBSP, PDI, findMentionSpans } from "./mentionTags.ts";
import { roomSidebarStore } from "./sidebar/roomSidebarStore.ts";

beforeEach(async () => {
  await enableAgentsPluginForTest();
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  roomSidebarStore.setState({ open: false, expanded: false, rooms: {} });
  resetDesktopKernelForTests();
});

function createStoreWithAgents() {
  const store = createWorkspaceStore({ demoMode: "preview" });
  const base = store.getState().state!;
  const rooms = (base.rooms ?? []).map((r) =>
    r.id === 2
      ? {
          ...r,
          agents: [
            { agent: "main", mode: "active" as const, lanePolicy: "per_channel" as const, role: "member" as const, name: "OpenSecond" },
            {
              agent: "designer",
              mode: "listen" as const,
              lanePolicy: "per_channel" as const,
              role: "member" as const,
              name: "Product Designer",
            },
            {
              agent: "researcher",
              mode: "mention" as const,
              lanePolicy: "per_channel" as const,
              role: "member" as const,
              name: "Researcher",
            },
          ],
        }
      : r,
  );
  const agents = [
    ...(base.agents ?? []),
    { id: "designer", name: "Product Designer", principal: "", room: 20, enabled: true, pendingApprovals: 0 },
    { id: "researcher", name: "Researcher", principal: "", room: 21, enabled: true, pendingApprovals: 0 },
  ];
  store.setState({ state: { ...base, rooms, agents } });
  return store;
}

function renderWithStore(store: ReturnType<typeof createStoreWithAgents>, node: React.ReactNode) {
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{node}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
}

const input = () => screen.getByTestId<HTMLTextAreaElement>("composer-input");

describe("desktop inline mention tags", () => {
  it("shows @Product Designer once inline in the accent color with no chip row or hyphen", () => {
    const store = createStoreWithAgents();
    renderWithStore(store, <Composer roomId={2} roomName="general" isWorking={false} voiceSupported={false} />);

    fireEvent.change(input(), { target: { value: "@Product De", selectionStart: 11 } });
    expect(screen.getByTestId("mention-typeahead")).toHaveTextContent("Product Designer");
    fireEvent.keyDown(input(), { key: "Enter" });

    expect(store.getState().drafts[2]).toBe(`@Product${NBSP}Designer `);
    expect(screen.queryByTestId("composer-mention-chips")).not.toBeInTheDocument();
    expect(screen.queryByTestId("composer-mention-chip")).not.toBeInTheDocument();

    const inlineTag = screen.getByTestId("composer-inline-mention");
    expect(inlineTag.textContent).toBe(`@Product${NBSP}Designer`);
    expect(inlineTag).not.toHaveTextContent("@Product-Designer");
    expect(inlineTag).toHaveStyle({ color: mentionTagColor(castRoleFor({ id: "designer", name: "Product Designer" }), "dark") });
  });

  it("removes the entire tag with a single Backspace and Forward Delete", () => {
    const store = createStoreWithAgents();
    renderWithStore(store, <Composer roomId={2} roomName="general" isWorking={false} voiceSupported={false} />);

    fireEvent.change(input(), { target: { value: `@Product${NBSP}Designer `, selectionStart: 18 } });
    input().setSelectionRange(18, 18);
    fireEvent.keyDown(input(), { key: "Backspace" });
    expect(store.getState().drafts[2]).toBe("");

    fireEvent.change(input(), { target: { value: `@Product${NBSP}Designer hello`, selectionStart: 0 } });
    input().setSelectionRange(0, 0);
    fireEvent.keyDown(input(), { key: "Delete" });
    expect(store.getState().drafts[2]).toBe("hello");
  });

  it("handles multiple tags independently with their own role colors", () => {
    const store = createStoreWithAgents();
    renderWithStore(store, <Composer roomId={2} roomName="general" isWorking={false} voiceSupported={false} />);

    fireEvent.change(input(), { target: { value: `@Product${NBSP}Designer and @Researcher`, selectionStart: 34 } });
    const tags = screen.getAllByTestId("composer-inline-mention");
    expect(tags).toHaveLength(2);
    expect(tags[0]!.textContent).toBe(`@Product${NBSP}Designer`);
    expect(tags[1]!.textContent).toBe("@Researcher");

    input().setSelectionRange(34, 34);
    fireEvent.keyDown(input(), { key: "Backspace" });
    expect(store.getState().drafts[2]).toBe(`@Product${NBSP}Designer and `);
    expect(screen.getAllByTestId("composer-inline-mention")).toHaveLength(1);
  });

  it("isolates tags in RTL Arabic text and strips marks on copy and send", async () => {
    const store = createStoreWithAgents();
    renderWithStore(store, <Composer roomId={2} roomName="general" isWorking={false} voiceSupported={false} />);

    fireEvent.change(input(), { target: { value: "@Product Designer مرحبا", selectionStart: 23 } });
    expect(store.getState().drafts[2]).toBe(`${FSI}@Product${NBSP}Designer${PDI} مرحبا`);
    expect(input()).toHaveAttribute("dir", "rtl");

    const setData = vi.fn();
    input().setSelectionRange(0, store.getState().drafts[2]!.length);
    fireEvent.copy(input(), { clipboardData: { setData } });
    expect(setData).toHaveBeenCalledWith("text/plain", "@Product Designer مرحبا");

    await store.getState().sendMessage(2);
    const msgs = store.getState().roomMessages[2] ?? [];
    expect(msgs.at(-1)?.text).toBe("@Product-Designer مرحبا");
  });

  it("wires Dr. Ada spaced, Product vs Product Designer longest-match, and tidies old drafts on open", async () => {
    const store = createStoreWithAgents();
    const base = store.getState().state!;
    store.setState({
      state: {
        ...base,
        rooms: (base.rooms ?? []).map((r) =>
          r.id === 2
            ? {
                ...r,
                agents: [
                  ...(r.agents ?? []),
                  {
                    agent: "product",
                    mode: "mention" as const,
                    lanePolicy: "per_channel" as const,
                    role: "member" as const,
                    name: "Product",
                  },
                  {
                    agent: "dr-ada",
                    mode: "mention" as const,
                    lanePolicy: "per_channel" as const,
                    role: "member" as const,
                    name: "Dr. Ada",
                  },
                ],
              }
            : r,
        ),
        agents: [
          ...(base.agents ?? []),
          { id: "product", name: "Product", principal: "", room: 22, enabled: true, pendingApprovals: 0 },
          { id: "dr-ada", name: "Dr. Ada", principal: "", room: 23, enabled: true, pendingApprovals: 0 },
        ],
      },
      drafts: { ...store.getState().drafts, 2: "@Product-Designer and @Dr. Ada check" },
    });
    renderWithStore(store, <Composer roomId={2} roomName="general" isWorking={false} voiceSupported={false} />);

    await waitFor(() => expect(store.getState().drafts[2]).toBe(`@Product${NBSP}Designer and @Dr.${NBSP}Ada check`));

    await store.getState().sendMessage(2);
    const msgs = store.getState().roomMessages[2] ?? [];
    expect(msgs.at(-1)?.text).toBe("@Product-Designer and @Dr. Ada check");
  });

  it("omits To: picker across tag states, supports Option-Backspace, skips Cmd-Backspace and IME, and announces changes", () => {
    const store = createStoreWithAgents();
    renderWithStore(store, <Composer roomId={2} roomName="general" isWorking={false} voiceSupported={false} />);
    expect(screen.queryByTestId("composer-to")).not.toBeInTheDocument();

    fireEvent.change(input(), { target: { value: "@Research", selectionStart: 9 } });
    fireEvent.keyDown(input(), { key: "Enter" });
    expect(screen.getByTestId("composer-mention-live")).toHaveTextContent("Researcher tagged");
    expect(screen.queryByTestId("composer-to")).not.toBeInTheDocument();

    fireEvent.change(input(), { target: { value: `@Researcher and @Product${NBSP}Designer `, selectionStart: 34 } });
    expect(screen.queryByTestId("composer-to")).not.toBeInTheDocument();

    // IME composition should ignore Enter/Backspace handling.
    fireEvent.compositionStart(input());
    fireEvent.keyDown(input(), { key: "Backspace", isComposing: true });
    expect(store.getState().drafts[2]).toBe(`@Researcher and @Product${NBSP}Designer `);
    fireEvent.compositionEnd(input(), { currentTarget: { value: store.getState().drafts[2], selectionStart: 34 } });

    // Cmd-Backspace is left to the browser.
    input().setSelectionRange(34, 34);
    const cmdEv = fireEvent.keyDown(input(), { key: "Backspace", metaKey: true });
    expect(cmdEv).toBe(true);

    // Option-Backspace removes the whole tag and announces removal.
    input().setSelectionRange(34, 34);
    fireEvent.keyDown(input(), { key: "Backspace", altKey: true });
    expect(store.getState().drafts[2]).toBe("@Researcher and ");
    expect(screen.getByTestId("composer-mention-live")).toHaveTextContent("Product Designer removed");
  });

  it("sends expected wire payloads for no tag, one tag, and two tags without rendering To: in dark or light mode", async () => {
    for (const scheme of ["dark", "light"] as const) {
      localStorage.setItem("opensecond:appearance", scheme);
      const store = createStoreWithAgents();
      const { unmount } = render(
        <ThemeProvider>
          <ToastProvider>
            <WorkspaceStoreProvider value={store}>
              <Composer roomId={2} roomName="general" isWorking={false} voiceSupported={false} />
            </WorkspaceStoreProvider>
          </ToastProvider>
        </ThemeProvider>,
      );

      for (const [draft, expected] of [
        ["Check the banner", "Check the banner"],
        [`@Product${NBSP}Designer check the banner`, "@Product-Designer check the banner"],
        [`@Product${NBSP}Designer and @Researcher check the banner`, "@Product-Designer and @Researcher check the banner"],
      ] as const) {
        fireEvent.change(input(), { target: { value: draft, selectionStart: draft.length } });
        expect(screen.queryByTestId("composer-to")).not.toBeInTheDocument();
        await store.getState().sendMessage(2);
        expect((store.getState().roomMessages[2] ?? []).at(-1)?.text).toBe(expected);
      }

      unmount();
    }
  });

  it("uses updated human mention tag colors in light and dark schemes", () => {
    expect(mentionTagColor("human", "dark")).toBe("#A9CBF6");
    expect(mentionTagColor("human", "light")).toBe("#1E5296");
  });

  it("returns focus to the clicked mention tag when closing Agent Info", async () => {
    const store = createStoreWithAgents();
    const { setRoomSidebarOpen } = await import("./sidebar/roomSidebarStore.ts");
    renderWithStore(
      store,
      <MessageBubble
        roomId={2}
        message={{ id: 100, mine: true, text: "Check @Product-Designer", time: "10:00", at: "2026-12-24T20:00:00Z" }}
        authorLabel="OpenSecond"
        authorRole="lead"
        mentions={["Product Designer"]}
        isPinned={false}
        isHighlighted={false}
        onNavigate={vi.fn()}
        onOpenExternal={vi.fn()}
        onOpenReport={vi.fn()}
        onReply={vi.fn()}
        onJumpToMessage={vi.fn()}
        onPinToggle={vi.fn()}
        onOpenTrace={vi.fn()}
      />,
    );

    const tag = screen.getByTestId("mention-tag");
    fireEvent.click(tag);
    expect(roomSidebarStore.getState().open).toBe(true);
    setRoomSidebarOpen(false);
    await waitFor(() => expect(tag).toHaveFocus());
  });

  it("renders colored inline tags in sent bubbles (spaced and legacy hyphenated) and opens Agent Info directly on click", () => {
    const store = createStoreWithAgents();
    const onNavigate = vi.fn();
    renderWithStore(
      store,
      <MessageBubble
        roomId={2}
        message={{ id: 99, mine: true, text: "Check with @Product-Designer please", time: "10:00", at: "2026-12-24T20:00:00Z" }}
        authorLabel="OpenSecond"
        authorRole="lead"
        mentions={["Product Designer", "Researcher"]}
        isPinned={false}
        isHighlighted={false}
        onNavigate={onNavigate}
        onOpenExternal={vi.fn()}
        onOpenReport={vi.fn()}
        onReply={vi.fn()}
        onJumpToMessage={vi.fn()}
        onPinToggle={vi.fn()}
        onOpenTrace={vi.fn()}
      />,
    );

    expect(screen.queryByTestId("mention-chip")).not.toBeInTheDocument();
    const tag = screen.getByTestId("mention-tag");
    expect(tag).toHaveTextContent("@Product Designer");
    expect(tag).toHaveStyle({ color: mentionTagColor(castRoleFor({ id: "designer", name: "Product Designer" }), "dark") });

    fireEvent.click(tag);
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[2]?.inspectAgentId).toBe("designer");
  });

  it("ignores mentions inside backtick code spans", () => {
    const entries = [{ id: "designer", name: "Product Designer" }];
    const text = "run `@Product Designer` then @Product Designer";
    const spans = findMentionSpans(text, entries);
    expect(spans).toHaveLength(1);
    expect(spans[0]!.start).toBe(text.lastIndexOf("@Product Designer"));
    expect(spans[0]!.raw).toBe("@Product Designer");
  });
});
