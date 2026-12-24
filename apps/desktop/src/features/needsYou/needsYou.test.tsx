import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Approval, ConnectionView, Decision, Issue, Project, WorkRow } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { PREVIEW_APPROVALS, PREVIEW_DECISIONS_BY_TASK, PREVIEW_ISSUES, PREVIEW_NEEDS_WORK, isoDayOffset } from "@/features/phase3Data.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { DecisionCard } from "./DecisionCard.tsx";
import { HoldToConfirmButton } from "./HoldToConfirmButton.tsx";
import { NeedsYouPage } from "./NeedsYouPage.tsx";
import { classifyNeedWhen, groupNeedsByProject, groupNeedsByUrgency } from "./needsGrouping.ts";
import {
  buildNeedsItems,
  buildParkedProjectsSummary,
  buildSplitQueueSections,
  classifyDecisionGate,
  classifyRiskTier,
  deriveDecisionWeight,
  getNextOpenProject,
  groupActiveProjects,
} from "./needsModel.ts";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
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

describe("Needs You grouping logic", () => {
  const today = "2026-12-03";
  const rows: WorkRow[] = [
    {
      id: "1",
      kind: "task",
      task: 1,
      title: "Overdue ask",
      who: "owner",
      state: "needs_you",
      need: "choose",
      pid: 10,
      decideBy: "2026-12-01",
    },
    {
      id: "2",
      kind: "task",
      task: 2,
      title: "This week approve",
      who: "owner",
      state: "needs_you",
      need: "approve",
      pid: 11,
      decideBy: "2026-12-06",
    },
    { id: "3", kind: "task", task: 3, title: "Month ask", who: "owner", state: "needs_you", need: "do", decideBy: "2026-12-20" },
    {
      id: "4",
      kind: "task",
      task: 4,
      title: "Far future ask",
      who: "owner",
      state: "needs_you",
      need: "choose",
      pid: 10,
      decideBy: "2027-02-15",
    },
    {
      id: "5",
      kind: "task",
      task: 5,
      title: "Paused ask",
      who: "owner",
      state: "needs_you",
      need: "approve",
      pid: 10,
      decideBy: "2026-12-03",
      paused: true,
    },
  ];

  const projects: Project[] = [
    { id: 10, name: "Desktop", priority: 1, kind: "deliverable", hard: true, status: "active", open: 2, doneWeek: 1, hoursLeft: 4 },
    { id: 11, name: "Design", priority: 2, kind: "ongoing", hard: false, status: "active", open: 1, doneWeek: 1, hoursLeft: 2 },
  ];

  it("classifies Today/Overdue, This Week, This Month, and folded Later accurately", () => {
    expect(classifyNeedWhen(rows[0]!, today)).toBe("today");
    expect(classifyNeedWhen(rows[1]!, today)).toBe("week");
    expect(classifyNeedWhen(rows[2]!, today)).toBe("month");
    expect(classifyNeedWhen(rows[3]!, today)).toBe("later");
    expect(classifyNeedWhen(rows[4]!, today)).toBe("later");
  });

  it("groups by urgency excluding Later into folded array", () => {
    const grouped = groupNeedsByUrgency(rows, today);
    expect(grouped.buckets.map((b) => b.key)).toEqual(["today", "week", "month"]);
    expect(grouped.later.map((r) => r.task)).toEqual([5, 4]);
  });

  it("groups by project placing unassigned under Other last", () => {
    const grouped = groupNeedsByProject(rows, projects, today);
    expect(grouped.groups.map((g) => g.name)).toEqual(["Desktop", "Design", "Other"]);
    expect(grouped.later).toHaveLength(2);
  });
});

describe("Redesigned Needs model: 4 gates, 3 risk tiers, project-blocked queue & focus helpers", () => {
  it("classifies the 4 decision gates and 3 risk tiers cleanly from real task and approval data", () => {
    const paymentAppr: Approval = PREVIEW_APPROVALS[1]!; // kind: "payment", amountCents: 14900
    const sendAppr: Approval = PREVIEW_APPROVALS[0]!; // kind: "send"
    const deployAppr: Approval = PREVIEW_APPROVALS[2]!; // kind: "deploy"

    expect(classifyDecisionGate({ source: "approval", approval: sendAppr })).toBe("approve");
    expect(classifyDecisionGate({ source: "approval", approval: deployAppr })).toBe("verify");
    expect(classifyDecisionGate({ source: "task", needKind: "choose", decision: PREVIEW_DECISIONS_BY_TASK[205]! })).toBe("choose");
    expect(classifyDecisionGate({ source: "task", needKind: "do", decision: PREVIEW_DECISIONS_BY_TASK[207]! })).toBe("handoff");
    expect(
      classifyDecisionGate({
        source: "task",
        needKind: "approve",
        title: "Review release notes before publish",
        decision: { question: "Verify public release checklist?", options: ["Publish", "Hold"] },
      }),
    ).toBe("verify");

    const payTier = classifyRiskTier({ source: "approval", gate: "approve", approval: paymentAppr });
    expect(payTier.tier).toBe(3);
    expect(payTier.reason).toContain("Payment");

    const secTier = classifyRiskTier({
      source: "approval",
      gate: "approve",
      approval: { ...sendAppr, kind: "account_security", amountCents: null },
    });
    expect(secTier.tier).toBe(3);

    const deleteTier = classifyRiskTier({
      source: "task",
      gate: "approve",
      title: "Delete production database pg-prod-01",
      decision: { question: "Irreversible drop table confirmation", options: ["Drop", "Cancel"] },
    });
    expect(deleteTier.tier).toBe(3);

    const sendTier = classifyRiskTier({ source: "approval", gate: "approve", approval: sendAppr });
    expect(sendTier.tier).toBe(2);
  });

  it("orders Blocking now first, groups remaining items by urgency-sorted active projects, and updates active pills", () => {
    const projects: Project[] = [
      { id: 10, name: "Desktop Shell", priority: 1, kind: "deliverable", hard: true, status: "active", open: 2, doneWeek: 1, hoursLeft: 4 },
      { id: 11, name: "Design System", priority: 1, kind: "ongoing", hard: false, status: "active", open: 1, doneWeek: 1, hoursLeft: 2 },
      {
        id: 12,
        name: "Local Home Runtime",
        priority: 2,
        kind: "deliverable",
        hard: false,
        status: "active",
        open: 2,
        doneWeek: 1,
        hoursLeft: 3,
      },
      {
        id: 13,
        name: "Release Pipeline",
        priority: 3,
        kind: "deliverable",
        hard: false,
        status: "paused",
        open: 1,
        doneWeek: 0,
        hoursLeft: 1,
      },
    ];
    const items = buildNeedsItems({
      workingRows: PREVIEW_NEEDS_WORK,
      issues: PREVIEW_ISSUES,
      approvals: PREVIEW_APPROVALS,
      projects,
      previewDecisions: PREVIEW_DECISIONS_BY_TASK,
    });

    const sections = buildSplitQueueSections(items, {
      projectFilter: "all",
      focusedProjectKey: null,
      weightFilter: "all",
    });

    expect(sections.blockingItems.length).toBeGreaterThanOrEqual(2);
    expect(sections.laterItems.map((it) => it.taskId)).toContain(211);
    const activeProjPills = groupActiveProjects(items, "all");
    // Paused project 13 only has a Later item, so it is excluded from active-only project pills
    expect(activeProjPills.map((p) => p.projectKey)).not.toContain("13");

    const onlyYouItems = items.filter((it) => deriveDecisionWeight(it) === "only-you");
    expect(onlyYouItems.some((it) => it.tier === 3)).toBe(true);
    expect(onlyYouItems.some((it) => it.gate === "handoff")).toBe(true);

    const parked = buildParkedProjectsSummary(items, "11");
    // Two projects, and "Other": the external agent's approval belongs to no project.
    expect(parked.projectCount).toBe(3);
    expect(getNextOpenProject(items, "11")?.projectKey).toBe("10");
  });
});

describe("HoldToConfirmButton, DecisionCard & NeedsYouPage interactions", () => {
  it("blocks single clicks and early releases on Tier 3 hold button, confirming only after 1.2s pointer or keyboard hold", () => {
    vi.useFakeTimers();
    const onConfirm = vi.fn();
    const onEarlyRelease = vi.fn();

    renderWithProviders(<HoldToConfirmButton label="Hold to confirm ($149.00)" onConfirm={onConfirm} onEarlyRelease={onEarlyRelease} />);
    const btn = screen.getByTestId("tier3-hold-btn");

    // Single click is blocked
    fireEvent.click(btn);
    expect(onConfirm).not.toHaveBeenCalled();

    // Early release (< 1.2s) triggers warning callback without confirming
    fireEvent.pointerDown(btn, { button: 0 });
    act(() => {
      vi.advanceTimersByTime(450);
    });
    fireEvent.pointerUp(btn);
    expect(onConfirm).not.toHaveBeenCalled();
    expect(onEarlyRelease).toHaveBeenCalledTimes(1);

    // Full 1.2s pointer hold confirms
    fireEvent.pointerDown(btn, { button: 0 });
    act(() => {
      vi.advanceTimersByTime(1250);
    });
    expect(onConfirm).toHaveBeenCalledTimes(1);

    // Keyboard Space hold for 1.2s also confirms
    fireEvent.keyDown(btn, { key: " " });
    act(() => {
      vi.advanceTimersByTime(1250);
    });
    expect(onConfirm).toHaveBeenCalledTimes(2);
  });

  it("renders structured comparison cards with recommended pill and submits selected option", async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    const decision: Decision = {
      question: "Pick queue strategy",
      recommend: 0,
      options: ["Queue FIFO", "Interrupt"],
      choices: [
        {
          label: "Option A",
          title: "Queue FIFO",
          badge: "Safe",
          summary: "Keep queued items visible",
          fields: [
            { k: "Mode", v: "queue" },
            { k: "Risk", v: "Zero truncation" },
          ],
          why: "Best default",
          then: "Updates workspace",
        },
        {
          label: "Option B",
          title: "Interrupt",
          summary: "Steer immediately",
        },
      ],
    };

    renderWithProviders(
      <DecisionCard
        taskId={205}
        taskKey="E-205"
        title="Composer behavior"
        needKind="choose"
        decideBy={isoDayOffset(0)}
        hardBy
        decision={decision}
        onSubmitChoice={onSubmit}
      />,
    );

    expect(screen.getByText("Recommended")).toBeInTheDocument();
    expect(screen.getByText("Zero truncation")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /Confirm · Queue FIFO/i }));
    await waitFor(() => expect(onSubmit).toHaveBeenCalledWith("Queue FIFO"));
  });

  it("allows editing and submitting draft replies and folds evidence underneath", async () => {
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    renderWithProviders(
      <DecisionCard
        taskId={206}
        title="Release announcement"
        decision={{
          question: "Send note?",
          options: ["Approve", "Hold"],
          draft: "Initial release text",
        }}
        evidence={{
          body: "Detailed changelog readiness audit.",
          history: [{ at: new Date().toISOString(), who: "assistant", text: "Drafted changelog note." }],
        }}
        onSubmitChoice={onSubmit}
      />,
    );

    expect(screen.queryByText("Detailed changelog readiness audit.")).not.toBeInTheDocument();
    fireEvent.click(screen.getByTestId("evidence-toggle-206"));
    expect(screen.getByText("Detailed changelog readiness audit.")).toBeInTheDocument();

    const textarea = screen.getByLabelText("Draft reply for Release announcement");
    fireEvent.change(textarea, { target: { value: "Edited release text v2" } });
    fireEvent.click(screen.getByRole("button", { name: /Send edited draft/i }));
    await waitFor(() => expect(onSubmit).toHaveBeenCalledWith("Edited release text v2"));
  });

  it("supports split-queue project filters, decision weights, Tier 1 Later + Undo, Tier 3 A-block, Focus Sweep, and Project Closure", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    renderWithProviders(<NeedsYouPage onOpenExternal={() => undefined} />, store);

    expect(screen.getByTestId("needs-approvals-banner")).toBeInTheDocument();
    expect(screen.getByTestId("needs-group-blocking")).toBeInTheDocument();
    expect(screen.getByTestId("project-pill-10")).toBeInTheDocument();
    expect(screen.getByTestId("project-pill-11")).toBeInTheDocument();
    expect(screen.getByTestId("project-pill-12")).toBeInTheDocument();

    // Filter by Decision Weight -> Only you surfaces Tier 3 payment approval & Take Over handoff
    fireEvent.click(screen.getByRole("radio", { name: "Only you" }));
    expect(screen.getByTestId("queue-item-approval-402")).toBeInTheDocument();
    expect(screen.getByTestId("queue-item-task-207")).toBeInTheDocument();
    expect(screen.queryByTestId("queue-item-task-205")).not.toBeInTheDocument();

    // Select Tier 3 payment approval and verify keyboard shortcut 'A' is blocked
    fireEvent.click(screen.getByTestId("queue-item-approval-402"));
    expect(screen.getByTestId("tier3-banner")).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "a" });
    expect(screen.getByTestId("tier3-hold-warning")).toHaveTextContent(/Blocked: Tier 3 high-stakes actions/i);
    expect(screen.getByTestId("queue-item-approval-402")).toBeInTheDocument();

    // Switch back to All weights and test Tier 1 Later + Undo toast on E-205
    fireEvent.click(screen.getByRole("radio", { name: "All" }));
    fireEvent.click(screen.getByTestId("queue-item-task-205"));
    fireEvent.keyDown(window, { key: "l" });
    await waitFor(() => {
      expect(screen.queryByTestId("queue-item-task-205")).not.toBeInTheDocument();
    });
    const undoBtn = await screen.findByRole("button", { name: "Undo" });
    fireEvent.click(undoBtn);
    expect(screen.getByTestId("queue-item-task-205")).toBeInTheDocument();

    // Open Focus Sweep with 'F' and close with 'Escape'
    fireEvent.keyDown(window, { key: "f" });
    expect(screen.getByTestId("focus-sweep-overlay")).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByTestId("focus-sweep-overlay")).not.toBeInTheDocument();

    // Enter Project Focus Mode for Desktop Shell (project 10)
    fireEvent.click(screen.getByTestId("project-pill-10"));
    fireEvent.click(screen.getByTestId("focus-project-pill-10"));
    expect(screen.getByTestId("project-focus-banner")).toHaveTextContent(/Focus: Desktop Shell/i);

    // Open parked projects switcher popover
    fireEvent.click(screen.getByTestId("parked-switcher-btn"));
    expect(screen.getByTestId("parked-switcher-popover")).toBeInTheDocument();

    // Resolve both Desktop Shell active items (approval-401 first since it's Blocking, then task-206) to trigger Zeigarnik closure screen
    const apprCard = screen.getByTestId("decision-card-approval-401");
    fireEvent.click(within(apprCard).getByRole("button", { name: /Send it/i }));
    const task206Card = await screen.findByTestId("decision-card-206");
    fireEvent.click(within(task206Card).getByRole("button", { name: /Send release note/i }));

    const closure = await screen.findByTestId("project-closure-screen");
    expect(closure).toHaveTextContent("Desktop Shell is clear");
    expect(within(screen.getByTestId("closure-decisions-list")).getByText("E-206")).toBeInTheDocument();

    // Continue to next project from closure CTA
    fireEvent.click(screen.getByTestId("closure-next-project"));
    expect(screen.getByTestId("project-focus-banner")).toHaveTextContent(/Focus:/i);

    // Exit Focus
    fireEvent.click(screen.getByTestId("exit-project-focus"));
    expect(screen.queryByTestId("project-focus-banner")).not.toBeInTheDocument();

    // Clicking approvals pill navigates to Approvals route
    fireEvent.click(screen.getByTestId("needs-approvals-banner"));
    expect(store.getState().route).toEqual({ kind: "approvals" });
  });

  it("marks the clicked queue item and the active project pill with the focal selection, on a header band apart from the queue rail", () => {
    const store = createWorkspaceStore({ demoMode: null });
    renderWithProviders(<NeedsYouPage onOpenExternal={() => undefined} />, store);

    // The header band and the filter bar sit on the stage ground, never on the queue's pane rail.
    for (const id of ["needs-you-header", "needs-you-filter-bar"]) {
      expect(screen.getByTestId(id).className).toContain("bg-[var(--eh-bg)]");
      expect(screen.getByTestId(id).className).not.toContain("eh-pane-rail");
    }
    expect(screen.getByRole("complementary", { name: "Project-blocked decision queue" }).className).toContain("bg-[var(--eh-bg)]");

    const picked = screen.getByTestId("queue-item-task-207");
    fireEvent.click(picked);
    expect(picked).toHaveAttribute("aria-current", "true");
    expect(picked.className).toContain("eh-selected");
    // Exactly one row reads as clicked; the rest stay quiet.
    const queueRows = screen.getAllByTestId(/^queue-item-/);
    expect(queueRows.filter((row) => row.getAttribute("aria-current") === "true")).toEqual([picked]);
    for (const row of queueRows.filter((r) => r !== picked)) expect(row.className).not.toContain("eh-selected");

    // The active "All" pill carries the selection tokens; an idle pill does not.
    const all = screen.getByTestId("project-pill-all");
    expect(all).toHaveAttribute("aria-pressed", "true");
    expect(all.className).toContain("bg-[var(--eh-selected-bg)]");
    expect(screen.getByTestId("project-pill-10").className).not.toContain("bg-[var(--eh-selected-bg)]");
    fireEvent.click(screen.getByTestId("project-pill-10"));
    expect(screen.getByTestId("project-pill-10")).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByTestId("project-pill-10").className).toContain("border-[var(--eh-border-heavy)]");
    expect(screen.getByTestId("project-pill-all").className).not.toContain("bg-[var(--eh-selected-bg)]");
  });

  it("wires live taskDecide, todoPark + undo, and approval decisions to real server endpoints", async () => {
    const calls: Array<{ path: string; body: unknown }> = [];
    const liveProjects: Project[] = [
      { id: 10, name: "Desktop Shell", priority: 1, kind: "deliverable", hard: true, status: "active", open: 2, doneWeek: 0, hoursLeft: 3 },
    ];
    const liveIssues: Issue[] = [
      {
        id: 501,
        key: "E-501",
        title: "Choose build cache policy",
        owner: "owner",
        status: "waiting",
        pid: 10,
        project: "Desktop Shell",
        priority: 1,
        today: true,
        updated: "2026-12-04T06:00:00Z",
        decision: { question: "Pick cache mode", kind: "choose", options: ["Local", "Shared"], recommend: 0 },
      },
    ];
    const liveWorking: WorkRow[] = [
      {
        id: "work-501",
        kind: "task",
        task: 501,
        title: "Choose build cache policy",
        pid: 10,
        who: "owner",
        state: "needs_you",
        need: "choose",
        options: ["Local", "Shared"],
        decideBy: isoDayOffset(0),
      },
    ];
    const liveApproval: Approval = {
      id: 601,
      agent: "release-bot",
      agentName: "Release Bot",
      kind: "send",
      target: "#ops",
      summary: "Post maintenance notice",
      text: "Starting 5m maintenance window.",
      payloadHash: "sha256:abc123",
      approver: "owner",
      waitsOnOwner: true,
      task: 501,
      state: "pending",
      createdAt: "2026-12-04T06:05:00Z",
    };

    const fetchMock = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      let bodyPayload: unknown = undefined;
      if (typeof init?.body === "string") {
        bodyPayload = JSON.parse(init.body);
      }
      calls.push({ path: url.pathname, body: bodyPayload });
      if (url.pathname === "/api/approvals") {
        return Promise.resolve(
          new Response(JSON.stringify({ approvals: [liveApproval] }), { status: 200, headers: { "content-type": "application/json" } }),
        );
      }
      if (url.pathname === "/api/approvals/601/decision") {
        return Promise.resolve(
          new Response(JSON.stringify({ approval: { ...liveApproval, state: "approved" } }), {
            status: 200,
            headers: { "content-type": "application/json" },
          }),
        );
      }
      if (url.pathname === "/api/settings") {
        return Promise.resolve(
          new Response(JSON.stringify({ ok: true }), { status: 200, headers: { "content-type": "application/json" } }),
        );
      }
      if (url.pathname === "/api/state") {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              on: true,
              busy: false,
              unread: false,
              pending: 0,
              chat: [],
              earlier: false,
              room: 1,
              projects: liveProjects,
              issues: liveIssues,
              working: liveWorking,
              approvals: [liveApproval],
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          ),
        );
      }
      return Promise.resolve(new Response(JSON.stringify({}), { status: 200, headers: { "content-type": "application/json" } }));
    });
    vi.stubGlobal("fetch", fetchMock);

    const store = createWorkspaceStore({ demoMode: null });
    const baseState = store.getState().state!;
    store.setState({
      connectionMode: "live",
      activeUrl: "http://127.0.0.1:18990",
      state: {
        ...baseState,
        projects: liveProjects,
        issues: liveIssues,
        working: liveWorking,
        approvals: [liveApproval],
      },
    });

    renderWithProviders(<NeedsYouPage onOpenExternal={() => undefined} />, store);
    // Two asks open as calm cards; the full queue (with Later) is one tap away.
    fireEvent.click(await screen.findByTestId("waiting-show-queue"));
    await screen.findByTestId("queue-item-approval-601");

    // 1. Live Tier 1 Later + Undo -> todoPark with until, then todoPark: null
    fireEvent.click(screen.getByTestId("queue-item-task-501"));
    fireEvent.click(screen.getByRole("button", { name: "Later" }));
    await waitFor(() => {
      expect(calls.some((c) => c.path === "/api/settings" && (c.body as { todoPark?: number }).todoPark === 501)).toBe(true);
    });
    fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
    await waitFor(() => {
      expect(
        calls.some(
          (c) =>
            c.path === "/api/settings" &&
            (c.body as { todoPark?: number; until?: string | null }).todoPark === 501 &&
            (c.body as { until?: string | null }).until === null,
        ),
      ).toBe(true);
    });

    // 2. Live task decision -> taskDecide
    fireEvent.click(screen.getByTestId("queue-item-task-501"));
    fireEvent.click(screen.getByRole("button", { name: /Confirm · Local/i }));
    await waitFor(() => {
      expect(
        calls.some(
          (c) =>
            c.path === "/api/settings" &&
            (c.body as { taskDecide?: number; choice?: string }).taskDecide === 501 &&
            (c.body as { choice?: string }).choice === "Local",
        ),
      ).toBe(true);
    });

    // 3. Live approval decision -> /api/approvals/601/decision
    fireEvent.click(screen.getByTestId("queue-item-approval-601"));
    fireEvent.click(screen.getByRole("button", { name: /Send it/i }));
    await waitFor(() => {
      expect(
        calls.some(
          (c) =>
            c.path === "/api/approvals/601/decision" &&
            (c.body as { decision?: string; payloadHash?: string }).decision === "approve" &&
            (c.body as { payloadHash?: string }).payloadHash === "sha256:abc123",
        ),
      ).toBe(true);
    });
  });

  it("collapses weight filter, Focus Sweep, project pills bar, and empty queue column when nothing waits on the user", () => {
    const store = createWorkspaceStore({ demoMode: null });
    const baseState = store.getState().state!;
    store.setState({
      connectionMode: "live",
      state: {
        ...baseState,
        projects: [],
        issues: [],
        working: [],
        approvals: [],
      },
    });

    renderWithProviders(<NeedsYouPage onOpenExternal={() => undefined} />, store);
    expect(screen.getByTestId("header-urgent-count")).toHaveTextContent("All clear");
    expect(screen.queryByRole("radiogroup", { name: "Filter by decision weight" })).not.toBeInTheDocument();
    expect(screen.queryByTestId("focus-sweep-btn")).not.toBeInTheDocument();
    expect(screen.queryByTestId("project-pill-all")).not.toBeInTheDocument();
    expect(screen.queryByRole("complementary", { name: "Project-blocked decision queue" })).not.toBeInTheDocument();
    expect(screen.getByText("Nothing waiting on you")).toBeInTheDocument();
  });

  it("surfaces AuthExpired connection alerts with one-click Sign in & resume and Snooze 24h", async () => {
    const onOpenExternal = vi.fn();
    const calls: Array<{ method: string; url: string; body?: unknown }> = [];
    const expiredConn: ConnectionView = {
      id: "slack:team",
      kind: "app",
      connector: "slack",
      label: "Team Slack",
      spaces: [1],
      state: "needs_you",
      auth: "expired",
      groups: [],
      actionsThisWeek: 10,
      dependents: { tasks: 1, steps: 2, routines: 0 },
      alert: {
        kind: "connection_auth",
        connection: "slack:team",
        task: 777,
        title: "Sign in to Team Slack again",
        snoozed: false,
        action: "reauth",
        reauth: "/api/connections/slack:team/reauth",
      },
    };

    vi.stubGlobal(
      "fetch",
      vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
        const u = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
        const body: unknown = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
        calls.push({ method: init?.method ?? "GET", url: u.pathname, body });
        if (u.pathname === "/api/state") {
          return Promise.resolve(
            new Response(JSON.stringify({ room: 1, on: true, busy: false, unread: false, pending: 0, chat: [], earlier: false }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        if (u.pathname === "/api/approvals") {
          return Promise.resolve(
            new Response(JSON.stringify({ approvals: [] }), { status: 200, headers: { "content-type": "application/json" } }),
          );
        }
        if (u.pathname === "/api/connections") {
          return Promise.resolve(
            new Response(JSON.stringify({ connections: [expiredConn], kpis: {} }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        if (u.pathname === "/api/connections/slack%3Ateam/reauth") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                flowId: "flow-1",
                connectionId: "slack:team",
                authorizeUrl: "https://example.test/oauth/slack",
                state: "pending",
                startedAt: "2026-12-20T12:00:00Z",
                expiresAt: "2026-12-20T12:15:00Z",
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        return Promise.resolve(new Response(JSON.stringify(expiredConn), { status: 200, headers: { "content-type": "application/json" } }));
      }),
    );

    const store = createWorkspaceStore({ demoMode: null });
    const baseState = store.getState().state!;
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:8787" });
    store.setState({
      connectionMode: "live",
      connectionsCache: [expiredConn],
      state: { ...baseState, projects: [], issues: [], working: [], approvals: [] },
    });

    renderWithProviders(<NeedsYouPage onOpenExternal={onOpenExternal} />, store);
    expect(await screen.findByTestId("connection-auth-card-slack:team")).toHaveTextContent("2 steps paused");

    fireEvent.click(screen.getByTestId("reconnect-connection-slack:team"));
    await waitFor(() => {
      expect(calls.some((c) => c.method === "POST" && c.url === "/api/connections/slack%3Ateam/reauth")).toBe(true);
      expect(onOpenExternal).toHaveBeenCalledWith("https://example.test/oauth/slack");
    });

    fireEvent.click(screen.getByTestId("snooze-connection-slack:team"));
    await waitFor(() => {
      expect(calls.some((c) => c.method === "PATCH" && c.url === "/api/connections/slack%3Ateam")).toBe(true);
    });
    store.getState().dispose();
    vi.unstubAllGlobals();
  });
});
