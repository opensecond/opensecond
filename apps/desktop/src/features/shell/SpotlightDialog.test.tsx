import type { MirrorMessageSearchHit } from "@opensecond/client-sync/mirrorDb";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { OpenSecondBridge } from "@/shared/ipc.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { SpotlightDialog } from "./SpotlightDialog.tsx";

const HUT = "http://spotlight-fts.local:18990";
let originalBridge: OpenSecondBridge | undefined;

function installSearchMock(searchMessages: OpenSecondBridge["mirror"]["searchMessages"]) {
  const base = getDesktopBridge();
  window.opensecond = {
    ...base,
    mirror: {
      ...base.mirror,
      searchMessages,
    },
  };
}

function renderSpotlight(store: ReturnType<typeof createWorkspaceStore>) {
  return render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <SpotlightDialog isMac={false} />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
}

beforeEach(() => {
  originalBridge = window.opensecond;
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  if (originalBridge) {
    window.opensecond = originalBridge;
  } else {
    delete window.opensecond;
  }
});

describe("SpotlightDialog FTS5 offline message search", () => {
  it("debounces search, caps hits at 8, highlights matches, filters correctly, and opens selected room", async () => {
    vi.useFakeTimers();
    const hits: MirrorMessageSearchHit[] = Array.from({ length: 10 }, (_, idx) => ({
      roomId: idx === 0 ? 3 : idx + 10,
      messageId: 100 + idx,
      text: `Offline budget projection note #${idx + 1}`,
      mine: idx % 2 === 0,
      createdAt: "2026-12-27T10:00:00.000Z",
    }));
    const searchMessages = vi.fn(() => Promise.resolve(hits));
    installSearchMock(searchMessages);

    const store = createWorkspaceStore({ demoMode: null });
    store.setState({
      connectionMode: "live",
      primaryUrl: HUT,
      spotlightOpen: true,
    });
    renderSpotlight(store);

    const input = screen.getByTestId("spotlight-input");
    // Queries shorter than 2 characters do not hit SQLite FTS5.
    fireEvent.change(input, { target: { value: "b" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(120);
    });
    expect(searchMessages).not.toHaveBeenCalled();

    // Valid query debounces ~80ms.
    fireEvent.change(input, { target: { value: "budget" } });
    expect(searchMessages).not.toHaveBeenCalled();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(100);
    });
    expect(searchMessages).toHaveBeenCalledTimes(1);
    expect(searchMessages).toHaveBeenCalledWith(HUT, "budget");

    expect(screen.getByText("Messages")).toBeInTheDocument();
    const msgOptions = screen.getAllByTestId(/^spotlight-msg-/);
    expect(msgOptions).toHaveLength(8);
    expect(msgOptions[0]?.querySelector("mark")?.textContent?.toLowerCase()).toBe("budget");

    // Messages remain visible under the Chats filter and hide under Tasks.
    fireEvent.click(screen.getByTestId("spotlight-filter-chats"));
    expect(screen.getAllByTestId(/^spotlight-msg-/)).toHaveLength(8);
    fireEvent.click(screen.getByTestId("spotlight-filter-tasks"));
    expect(screen.queryAllByTestId(/^spotlight-msg-/)).toHaveLength(0);

    // Clicking a message hit switches room and closes Spotlight.
    fireEvent.click(screen.getByTestId("spotlight-filter-chats"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(100);
    });
    fireEvent.click(screen.getByTestId("spotlight-msg-3-100"));
    expect(store.getState().activeRoom).toBe(3);
    expect(store.getState().spotlightOpen).toBe(false);
  });

  it("discards stale out-of-order search responses and supports Enter selection", async () => {
    vi.useFakeTimers();
    let resolveFirst!: (value: MirrorMessageSearchHit[]) => void;
    let resolveSecond!: (value: MirrorMessageSearchHit[]) => void;
    const searchMessages = vi.fn((_server: string, query: string) => {
      if (query === "alpha") {
        return new Promise<MirrorMessageSearchHit[]>((resolve) => {
          resolveFirst = resolve;
        });
      }
      return new Promise<MirrorMessageSearchHit[]>((resolve) => {
        resolveSecond = resolve;
      });
    });
    installSearchMock(searchMessages);

    const store = createWorkspaceStore({ demoMode: null });
    store.setState({
      connectionMode: "live",
      primaryUrl: HUT,
      spotlightOpen: true,
    });
    renderSpotlight(store);

    const input = screen.getByTestId("spotlight-input");
    fireEvent.change(input, { target: { value: "alpha" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(90);
    });

    fireEvent.change(input, { target: { value: "beta" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(90);
    });

    // Newer query resolves first.
    await act(async () => {
      resolveSecond([{ roomId: 2, messageId: 222, text: "fresh beta result", mine: false, createdAt: "2026-12-27T11:00:00.000Z" }]);
      await Promise.resolve();
    });
    expect(screen.getByTestId("spotlight-msg-2-222")).toHaveTextContent("fresh beta result");

    // Stale query resolves later and must be ignored.
    await act(async () => {
      resolveFirst([{ roomId: 9, messageId: 999, text: "stale alpha result", mine: false, createdAt: "2026-12-27T09:00:00.000Z" }]);
      await Promise.resolve();
    });
    expect(screen.queryByTestId("spotlight-msg-9-999")).not.toBeInTheDocument();
    expect(screen.getByTestId("spotlight-msg-2-222")).toHaveTextContent("fresh beta result");

    // Press Enter on the highlighted message hit.
    fireEvent.keyDown(screen.getByTestId("spotlight-dialog"), { key: "Enter" });
    expect(store.getState().activeRoom).toBe(2);
    expect(store.getState().spotlightOpen).toBe(false);
  });

  it("matches rooms by deviceName, projectName, branch, and #prNumber", () => {
    const store = createWorkspaceStore({ demoMode: null });
    const baseState = store.getState().state!;
    store.setState({
      spotlightOpen: true,
      state: {
        ...baseState,
        rooms: [
          ...baseState.rooms,
          {
            id: 42,
            name: "Fix webhook retry",
            unread: 0,
            needs: 0,
            busy: false,
            active: true,
            projectName: "calico-billing",
            deviceName: "Office PC",
            branch: "fix/webhook-backoff",
            prNumber: 412,
          },
        ],
      },
    });
    renderSpotlight(store);

    const input = screen.getByTestId("spotlight-input");
    for (const q of ["office", "calico-billing", "webhook-backoff", "#412"]) {
      fireEvent.change(input, { target: { value: q } });
      const opt = screen.getByRole("option", { name: /Fix webhook retry/i });
      expect(opt).toHaveTextContent("calico-billing · Office PC · fix/webhook-backoff · #412");
    }
    fireEvent.click(screen.getByRole("option", { name: /Fix webhook retry/i }));
    expect(store.getState().activeRoom).toBe(42);
    expect(store.getState().spotlightOpen).toBe(false);
  });
});
