import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Approval } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { w1NeedsState } from "@/state/w1Fixtures.needs.ts";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { NeedsYouPage } from "./NeedsYouPage.tsx";
import { agoLabel, editorialHeading, fitsEditorial, heldUntilLabel, moneyLabel } from "./waitingCards.ts";
import type { NeedsItem } from "./needsModel.ts";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function json(body: unknown) {
  return Promise.resolve(new Response(JSON.stringify(body), { status: 200, headers: { "content-type": "application/json" } }));
}

function renderLive() {
  const needs = w1NeedsState(Date.now());
  const approvals = needs.approvals as Approval[];
  const calls: Array<{ path: string; body: unknown }> = [];
  vi.stubGlobal(
    "fetch",
    vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      calls.push({ path: url.pathname, body: typeof init?.body === "string" ? JSON.parse(init.body) : undefined });
      if (url.pathname === "/api/approvals") return json({ approvals });
      if (url.pathname.startsWith("/api/approvals/")) return json({ approval: { ...approvals[0], state: "approved" } });
      return json({ ok: true });
    }),
  );

  const store = createWorkspaceStore({ demoMode: null });
  const base = store.getState().state!;
  store.setState({
    connectionMode: "live",
    activeUrl: "http://127.0.0.1:18990",
    state: {
      ...base,
      projects: [],
      ...needs,
      agents: [{ id: "scout", name: "Scout", principal: "Alex", room: 12, enabled: true, pendingApprovals: 1 }],
    },
  });
  const ui: ReactNode = (
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <NeedsYouPage onOpenExternal={() => undefined} />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>
  );
  render(ui);
  return { calls, store };
}

describe("Waiting for your yes as calm cards", () => {
  it("counts the asks in words and keeps the serif tail", () => {
    expect(editorialHeading(3)).toEqual({ lead: "Three quick answers, ", tail: "then you\u2019re clear." });
    expect(editorialHeading(1).lead).toBe("One quick answer, ");
  });

  it("uses the cards only for a few asks, none parked and none a sign-in", () => {
    const item = { gate: "choose", connectionAlert: null } as unknown as NeedsItem;
    expect(fitsEditorial([item, item, item], 0)).toBe(true);
    expect(fitsEditorial([], 0)).toBe(false);
    expect(fitsEditorial([item, item, item, item, item], 0)).toBe(false);
    expect(fitsEditorial([item], 1)).toBe(false);
    expect(fitsEditorial([{ ...item, gate: "handoff" }], 0)).toBe(false);
  });

  it("writes money, ages and holds the way people say them", () => {
    expect(moneyLabel(24_800, "USD")).toBe("$248");
    expect(moneyLabel(1_250, "USD")).toBe("$12.50");
    const now = Date.parse("2026-12-21T15:00:00Z");
    expect(agoLabel("2026-12-21T14:52:00Z", now)).toBe("8 min ago");
    expect(agoLabel("2026-12-21T12:00:00Z", now)).toBe("3 hr ago");
    const late = new Date();
    late.setHours(23, 59, 0, 0);
    expect(heldUntilLabel(late.toISOString())).toBe("Held until midnight");
  });

  it("answers the comparison, the held fare and the note in place, through the real endpoints", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const { calls } = renderLive();

    expect(await screen.findByTestId("waiting-heading", {}, { timeout: 4000 })).toHaveTextContent(
      "Three quick answers, then you\u2019re clear.",
    );
    const compare = screen.getByTestId("waiting-card-compare");
    expect(within(compare).getByText("Who should do the studio fit-out?")).toBeInTheDocument();
    expect(within(compare).getByRole("radio", { name: /Northstar Build/ })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByTestId("waiting-lead-peek")).toBeInTheDocument();

    // Picking the other quote changes the yes; 1-tap shows a 5s mint Undo strip before committing.
    fireEvent.click(within(compare).getByRole("radio", { name: /Maple Ridge/ }));
    fireEvent.click(within(compare).getByRole("button", { name: "Yes, go with Maple Ridge" }));
    expect(await screen.findByTestId("needs-you-undo-strip")).toHaveTextContent("Approved · Maple Ridge");
    expect(calls.some((c) => c.path === "/api/settings")).toBe(false);

    // Undo cancels without committing.
    fireEvent.click(screen.getByTestId("needs-you-undo"));
    expect(screen.queryByTestId("needs-you-undo-strip")).not.toBeInTheDocument();
    expect(calls.some((c) => c.path === "/api/settings")).toBe(false);

    // Confirm again and let the 5s undo window elapse to commit.
    fireEvent.click(within(screen.getByTestId("waiting-card-compare")).getByRole("button", { name: "Yes, go with Maple Ridge" }));
    expect(await screen.findByTestId("needs-you-undo-strip")).toBeInTheDocument();
    act(() => {
      vi.advanceTimersByTime(5_100);
    });
    await waitFor(() =>
      expect(
        calls.some((c) => c.path === "/api/settings" && (c.body as { taskDecide?: number; choice?: string }).choice === "Maple Ridge"),
      ).toBe(true),
    );
    expect(await screen.findByTestId("waiting-heading", {}, { timeout: 4000 })).toHaveTextContent("Two quick answers");

    // The fare pays only after a full hold (Tier 3 skips Undo).
    const hold = screen.getByTestId("waiting-hold-pay");
    expect(hold).toHaveTextContent("Hold to pay $248");
    fireEvent.click(hold);
    expect(calls.some((c) => c.path === "/api/approvals/9502/decision")).toBe(false);
    fireEvent.keyDown(hold, { key: " " });
    act(() => {
      vi.advanceTimersByTime(1300);
    });
    await waitFor(() =>
      expect(calls.some((c) => c.path === "/api/approvals/9502/decision" && (c.body as { decision?: string }).decision === "approve")).toBe(
        true,
      ),
    );

    // The note to Maya shows the 5s mint Undo strip and sends after 5s.
    fireEvent.click(await screen.findByTestId("waiting-send"));
    expect(await screen.findByTestId("needs-you-undo-strip")).toBeInTheDocument();
    expect(calls.some((c) => c.path === "/api/approvals/9503/decision")).toBe(false);
    act(() => {
      vi.advanceTimersByTime(5_100);
    });
    await waitFor(() => expect(calls.some((c) => c.path === "/api/approvals/9503/decision")).toBe(true));
  });

  it("opens the full queue on request", async () => {
    renderLive();
    fireEvent.click(await screen.findByTestId("waiting-show-queue", {}, { timeout: 4000 }));
    expect(await screen.findByTestId("needs-you-header")).toBeInTheDocument();
    expect(screen.queryByTestId("waiting-for-yes")).not.toBeInTheDocument();
  });
});
