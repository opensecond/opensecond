import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ChatMsg } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { MessageList } from "./MessageList.tsx";

afterEach(cleanup);

const older: ChatMsg = {
  id: 1,
  mine: false,
  time: "1m",
  at: "2026-12-03T09:00:00Z",
  text: "Group by area?",
  suggestedReplies: [{ label: "Yes" }, { label: "No" }],
};
const answered: ChatMsg = { id: 2, mine: true, time: "1m", at: "2026-12-03T09:01:00Z", text: "Yes" };
const latest: ChatMsg = {
  id: 3,
  mine: false,
  time: "now",
  at: "2026-12-03T09:02:00Z",
  text: "Ship it today?",
  suggestedReplies: [{ label: "Yes, ship it" }, { label: "Not yet", message: "Not yet, hold it" }],
};

function list(messages: ChatMsg[], onQuickReply = vi.fn(), failed = 0) {
  const store = createWorkspaceStore({ demoMode: "preview" });
  render(
    <ThemeProvider initialReducedMotion={true}>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <MessageList
            roomId={1}
            roomName="OpenSecond"
            authorLabel="Ember"
            messages={messages}
            pinnedIds={new Set()}
            liveTurn={null}
            failedSends={Array.from({ length: failed }, (_, i) => ({
              localId: `f${i}`,
              room: 1,
              text: "x",
              files: [],
              error: "down",
              at: "",
            }))}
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
            onNavigate={vi.fn()}
            onOpenExternal={vi.fn()}
            onConnectHut={vi.fn()}
            onQuickReply={onQuickReply}
            isMac={false}
          />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return onQuickReply;
}

describe("quick replies", () => {
  it("shows only under the latest answer and sends the chip's message", () => {
    const onQuickReply = list([older, answered, latest]);
    const chips = screen.getAllByTestId("quick-replies");
    expect(chips).toHaveLength(1);
    expect(
      within(chips[0]!)
        .getAllByRole("button")
        .map((b) => b.textContent),
    ).toEqual(["Yes, ship it", "Not yet"]);
    fireEvent.click(screen.getByRole("button", { name: "Not yet" }));
    fireEvent.click(screen.getByRole("button", { name: "Yes, ship it" }));
    expect(onQuickReply.mock.calls).toEqual([
      [3, "Not yet, hold it"],
      [3, "Yes, ship it"],
    ]);
  });

  it("hides once the person wrote after the answer, or a send failed", () => {
    list([older, answered]);
    expect(screen.queryByTestId("quick-replies")).not.toBeInTheDocument();
    cleanup();
    list([older, answered, latest], vi.fn(), 1);
    expect(screen.queryByTestId("quick-replies")).not.toBeInTheDocument();
  });

  it("drops a reply's chips at once and sends the answer as the person's message", async () => {
    const store = createWorkspaceStore({ demoMode: "preview" });
    store.setState({ connectionMode: "preview", roomMessages: { 1: [older, answered, latest] } });
    store.getState().dropQuickReplies(1, 3);
    expect(store.getState().roomMessages[1]!.map((m) => m.suggestedReplies?.length ?? 0)).toEqual([2, 0, 0]);
    await store.getState().sendPrompt(1, "Yes, ship it");
    const last = store.getState().roomMessages[1]!.at(-1)!;
    expect(last).toMatchObject({ mine: true, text: "Yes, ship it" });
  });
});
