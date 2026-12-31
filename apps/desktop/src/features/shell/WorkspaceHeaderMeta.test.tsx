import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { RoomRow } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { WorkspaceHeader } from "./WorkspaceHeader.tsx";

afterEach(() => {
  cleanup();
});

function renderWithRoom(room: Partial<RoomRow>) {
  const store = createWorkspaceStore({ demoMode: "preview" });
  store.setState((s) => ({
    activeRoom: 1,
    state: {
      ...s.state!,
      room: 1,
      rooms: (s.state?.rooms ?? []).map((r) => (r.id === 1 ? { ...r, ...room } : r)),
    },
  }));
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <WorkspaceHeader isMac={false} />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

describe("WorkspaceHeader session metadata strip", () => {
  it("renders project, device, branch, diff counts, and open PR pill when room carries metadata", () => {
    renderWithRoom({
      projectName: "calico-billing",
      deviceName: "Office PC",
      deviceOnline: true,
      branch: "feat/retry",
      diffAdded: 42,
      diffRemoved: 10,
      prNumber: 412,
      prState: "open",
    });

    const meta = screen.getByTestId("header-session-meta");
    expect(meta).toHaveTextContent("calico-billing");
    expect(meta).toHaveTextContent("Office PC");
    expect(meta).toHaveTextContent("feat/retry");
    expect(meta).toHaveTextContent("+42");
    expect(meta).toHaveTextContent("-10");
    expect(within(meta).getByTestId("header-pr-pill")).toHaveTextContent("#412 open");
  });

  it("renders Cloud label and merged PR pill when deviceIsCloud and prState are set", () => {
    renderWithRoom({
      deviceIsCloud: true,
      prNumber: 404,
      prState: "merged",
    });

    const meta = screen.getByTestId("header-session-meta");
    expect(meta).toHaveTextContent("Cloud");
    expect(within(meta).getByTestId("header-pr-pill")).toHaveTextContent("#404 merged");
  });

  it("omits metadata strip when room has no Phase 1A metadata", () => {
    renderWithRoom({
      projectName: null,
      deviceName: null,
      deviceIsCloud: false,
      branch: null,
      diffAdded: null,
      diffRemoved: null,
      prNumber: null,
      prState: null,
    });

    expect(screen.queryByTestId("header-session-meta")).toBeNull();
  });
});
