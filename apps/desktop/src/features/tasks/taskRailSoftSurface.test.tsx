import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { SessionDetailPage } from "@/features/sessions/SessionDetailPage.tsx";
import { WorkspaceHeader } from "@/features/shell/WorkspaceHeader.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { TaskDetailPage } from "./TaskDetailPage.tsx";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function renderWithProviders(ui: ReactNode, store = createWorkspaceStore({ demoMode: null })) {
  const result = render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return { ...result, store };
}

/** Whether an element draws a border stroke (a `border`, `border-t`, `border-[…]` class), not just names one in a transition. */
const hasBorder = (el: Element) => el.className.split(/\s+/).some((c) => /^border(-[trblxy])?$|^border-\[/.test(c));

const openTask = (taskId: number, store?: ReturnType<typeof createWorkspaceStore>) =>
  renderWithProviders(<TaskDetailPage taskId={taskId} isMac={false} onOpenExternal={() => undefined} />, store);

describe("Task rail: tactile soft-surface stack", () => {
  it("leads a running Ultra Parallel task with one borderless soft hero: % ring, live step, meta, a 2px Parallel bar and flat agents", () => {
    const { store } = openTask(204);
    const surface = screen.getByTestId("task-rail-surface");
    expect(surface).toHaveAttribute("data-state", "running");
    expect(surface.className).toContain("bg-[var(--eh-soft-1)]");
    expect(hasBorder(surface)).toBe(false);

    const hero = within(surface).getByTestId("task-live-activity");
    const ring = hero.querySelector("[data-ring-state='running']")!;
    expect(ring).toHaveAccessibleName("4 of 6 steps");
    expect(ring).toHaveTextContent("67%");
    expect(hero).toHaveTextContent("is working");
    expect(hero.querySelector("[data-ember-state='working']")).not.toBeNull();
    expect(hero).toHaveTextContent("Connect Done / Not now / Archive keyboard shortcuts");
    expect(hero).toHaveTextContent(/Step 5 of 6 · .+ · ETA /);

    const parallel = within(surface).getByTestId("task-ultra-run");
    const bar = within(parallel).getByRole("progressbar", { name: "Parallel run budget" });
    expect(bar).toHaveAttribute("aria-valuenow", "45");
    expect(bar.className).toContain("h-[2px]");
    expect(parallel).toHaveTextContent("22.5k/50k");
    expect(parallel).toHaveTextContent("1/2");

    // Agents are flat hoverable rows: no box or darker pill around them.
    const agent = within(parallel).getByTestId("task-ultra-agent-1");
    expect(agent).toHaveTextContent("Contrast Auditor");
    expect(agent).toHaveTextContent("Checking contrast");
    expect(hasBorder(agent)).toBe(false);
    expect(agent.className).not.toMatch(/(^|\s)bg-/);
    expect(agent.className).toContain("hover:bg-[var(--eh-hover)]");
    fireEvent.click(agent);
    expect(store.getState().route).toEqual({ kind: "session", sessionId: "r-demo01", transcript: true });
  });

  it("lays the Plan unboxed on the rail: one header, one-line settled steps, and only the live step in one soft band", () => {
    openTask(204);
    const plan = screen.getByTestId("task-plan-checklist");
    // One Plan header, no outer fold, no bordered card, no segmented bar.
    expect(screen.queryByTestId("task-plan-fold")).not.toBeInTheDocument();
    expect(screen.getAllByText(/^Plan$/)).toHaveLength(1);
    expect(hasBorder(plan)).toBe(false);
    expect(within(plan).queryByRole("progressbar")).not.toBeInTheDocument();
    expect(within(plan).getByTestId("task-plan-toggle")).toHaveTextContent(/Plan\s*4 of 6\s*1 active · 1 skipped/);

    // Exactly one soft band: the active step with its substeps inside, no boxes within it.
    const bands = plan.querySelectorAll("[data-active-band='true']");
    expect(bands).toHaveLength(1);
    const band = bands[0] as HTMLElement;
    expect(band).toHaveAttribute("data-testid", "plan-step-4");
    expect(band.className).toContain("bg-[var(--eh-soft-1)]");
    expect(hasBorder(band)).toBe(false);
    expect(within(band).getByTestId("plan-step-41")).toBeInTheDocument();
    expect(hasBorder(within(band).getByTestId("plan-step-42"))).toBe(false);
    // Elapsed time inline and muted, no clock pill; the real note as plain text, no fake keycaps.
    expect(band.querySelector("[data-icon-name='clock']")).toBeNull();
    expect(band).toHaveTextContent(/12m \d{2}s/);
    expect(band).toHaveTextContent("Cmd/Ctrl+D, Cmd/Ctrl+L, Ctrl+Cmd+A");
    expect(band.querySelector("kbd")).toBeNull();

    // Settled steps are compact single lines, their notes kept for the tooltip.
    const skipped = within(plan).getByTestId("plan-step-6");
    expect(skipped).toHaveTextContent("Skipped");
    expect(skipped).not.toHaveTextContent("Legacy desktop client retired");
    expect(skipped).toHaveAttribute("title", expect.stringContaining("Legacy desktop client retired"));
    expect(skipped.querySelector(".truncate")).not.toBeNull();

    // The header folds the steps away.
    fireEvent.click(within(plan).getByTestId("task-plan-toggle"));
    expect(plan).toHaveAttribute("data-open", "false");
    expect(within(plan).queryByTestId("plan-step-4")).not.toBeInTheDocument();
  });

  it("keeps Brief, Activity & logs and Details flat on hairlines, with no soft box around them", () => {
    openTask(204);
    const folds = screen.getByTestId("task-folds");
    expect(folds.className).toContain("border-t");
    expect(folds.className).not.toContain("soft");
    expect(folds.className).not.toMatch(/rounded/);
    for (const id of ["task-brief-fold", "task-trace", "task-details-fold"]) {
      expect(within(folds).getByTestId(id)).toHaveAttribute("data-open", "false");
    }
    expect(screen.getByTestId("task-brief-fold").className).toContain("border-b");
  });

  it("houses a Needs You decision in the same soft top surface, with tactile choice tiles and a confirm", () => {
    openTask(205);
    const surface = screen.getByTestId("task-rail-surface");
    expect(surface).toHaveAttribute("data-state", "waiting");
    const card = within(surface).getByTestId("decision-card-205");
    expect(card).toHaveAttribute("data-flat", "true");
    expect(card).toHaveTextContent("Needs you");
    expect(card).toHaveTextContent("Pick the BusySendMode composer interaction");

    const tiles = within(card).getAllByRole("group");
    expect(tiles.length).toBeGreaterThanOrEqual(2);
    for (const tile of tiles) {
      expect(hasBorder(tile)).toBe(false);
      expect(tile.className).toMatch(/bg-\[var\(--eh-(hover|soft-2)\)\]/);
    }
    expect(tiles[0]).toHaveAttribute("aria-selected", "true");
    fireEvent.click(tiles[1]!);
    expect(tiles[1]).toHaveAttribute("aria-selected", "true");
    expect(tiles[0]).toHaveAttribute("aria-selected", "false");
    expect(within(card).getByRole("button", { name: /^Confirm · / })).toBeInTheDocument();
    // Nothing else claims the top slot while it waits: no live hero beside the decision.
    expect(within(surface).queryByTestId("task-live-activity")).not.toBeInTheDocument();
  });
});

describe("One composer: the room's 2-zone card in Task and Session views", () => {
  it("steers a task with the same elevated card a room uses, its runtime picker, context and file tools included", () => {
    openTask(204);
    const shell = screen.getByTestId("composer-shell");
    expect(shell.className).toContain("eh-composer-plane");
    expect(within(shell).getByLabelText("Message or steer task")).toHaveAttribute("placeholder", "Steer this task...");
    expect(within(shell).getByRole("button", { name: "Attach files" })).toBeInTheDocument();
    expect(within(shell).getByRole("button", { name: "Dictate" })).toBeInTheDocument();
    // The thread room's model picker and context live in the composer's toolbar.
    expect(within(shell).getByTestId("room-runtime-capsule")).toBeInTheDocument();
    // While the run streams with nothing typed, the ink circle is Stop; it asks before stopping the run.
    fireEvent.click(within(shell).getByTestId("stop-turn-button"));
    expect(screen.getByTestId("task-stop-confirm")).toBeInTheDocument();
  });

  it("shows a pasted image as a thumbnail and sends it with the words", async () => {
    vi.stubGlobal("URL", Object.assign(URL, { createObjectURL: vi.fn(() => "blob:pasted"), revokeObjectURL: vi.fn() }));
    openTask(304);
    const shell = screen.getByTestId("composer-shell");
    const input = within(shell).getByLabelText("Message or steer task");
    const image = new File([new Uint8Array([137, 80, 78, 71])], "shot.png", { type: "image/png" });
    fireEvent.paste(input, { clipboardData: { files: [image] } });
    const thumb = await within(shell).findByTestId("composer-attachment-image");
    expect(within(thumb).getByRole("img", { name: "shot.png" })).toHaveAttribute("src", "blob:pasted");

    fireEvent.change(input, { target: { value: "Use this layout" } });
    await waitFor(() => expect(within(shell).getByTestId("send-message-button")).toBeEnabled());
    fireEvent.click(within(shell).getByTestId("send-message-button"));
    await waitFor(() => expect(input).toHaveValue(""));
    expect(within(shell).queryByTestId("composer-attachment-image")).not.toBeInTheDocument();
  });

  it("writes to a run on a device in the same card, its queued follow-ups shown above the text", () => {
    const store = createWorkspaceStore({ demoMode: null });
    renderWithProviders(<SessionDetailPage sessionId="r-demo01" transcript isMac={false} onOpenExternal={() => undefined} />, store);
    const shell = screen.getByTestId("composer-shell");
    expect(shell.className).toContain("eh-composer-plane");
    expect(within(shell).getByLabelText("Send message to session")).toBeInTheDocument();
    expect(within(shell).getByRole("button", { name: "Attach files" })).toBeInTheDocument();
    // A run has no room of its own: its model sits in the page header, not a second picker here.
    expect(within(shell).queryByTestId("room-runtime-capsule")).not.toBeInTheDocument();
    expect(within(shell).getByTestId("composer-target-hint")).toHaveTextContent("1 queued");
  });
});

describe("Workspace header: no duplicate model pill", () => {
  it("leaves the room's model and machine picker to the composer alone", () => {
    const store = createWorkspaceStore({ demoMode: "preview" });
    renderWithProviders(<WorkspaceHeader isMac={false} />, store);
    expect(screen.getByTestId("room-notifications-trigger")).toBeInTheDocument();
    expect(screen.queryByTestId("room-header-model-chip")).not.toBeInTheDocument();
    expect(screen.queryByTestId("room-runtime-capsule")).not.toBeInTheDocument();
  });
});
