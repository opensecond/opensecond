import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Approval, ChatMsg, WorkRow } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { ChatRoomView } from "../ChatRoomView.tsx";
import { Composer } from "../Composer.tsx";
import {
  approvalNeedsFullReview,
  formatWorkedFor,
  helperIdentity,
  helperStatusWord,
  phaseWord,
  recapLabel,
  roomApprovals,
  roomQuestions,
  workedDurationMs,
} from "./agentSurfaces.ts";
import { ASK_SUGGESTIONS } from "./AskHome.tsx";
import { NeedsYouCard, QuestionCard } from "./HumanLoopCards.tsx";
import { HelperChip, WorkedRecap, RecapLine } from "./ThreadMarks.tsx";

afterEach(() => {
  cleanup();
  localStorage.clear();
});

function withProviders(node: ReactNode, store = createWorkspaceStore({ demoMode: null })) {
  return render(
    <ThemeProvider initialReducedMotion={true}>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{node}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
}

const approval = (over: Partial<Approval> = {}): Approval => ({
  id: 1,
  agent: "ember",
  kind: "post",
  target: "#design",
  summary: "Post the notes",
  payloadHash: "sha256:abc",
  approver: "owner",
  state: "pending",
  createdAt: "2026-12-03T06:40:00Z",
  ...over,
});

describe("agent surface helpers", () => {
  it("formats the Worked for duration", () => {
    expect(formatWorkedFor(400)).toBe("1s");
    expect(formatWorkedFor(42_000)).toBe("42s");
    expect(formatWorkedFor(64_000)).toBe("1m 4s");
    expect(formatWorkedFor(120_000)).toBe("2m");
    expect(formatWorkedFor(3_900_000)).toBe("1h 5m");
    expect(recapLabel(64_000, 5)).toBe("Worked for 1m 4s");
    expect(recapLabel(null, 1)).toBe("Worked through 1 step");
  });

  it("measures the work from the preceding user turn, only for traced replies", () => {
    const msgs: ChatMsg[] = [
      { id: 1, mine: true, text: "Go", time: "", at: "2026-12-03T06:41:00Z" },
      {
        id: 2,
        mine: false,
        text: "Done",
        time: "",
        at: "2026-12-03T06:42:04Z",
        trace: { steps: 2, files: 0, added: 0, removed: 0, commands: 0 },
      },
      { id: 3, mine: false, text: "Plain", time: "", at: "2026-12-03T06:43:00Z" },
    ];
    expect(workedDurationMs(msgs, 1)).toBe(64_000);
    expect(workedDurationMs(msgs, 2)).toBeNull();
    expect(workedDurationMs(msgs, 0)).toBeNull();
  });

  it("picks one phase word and drops generic copy and trailing ellipses", () => {
    expect(phaseWord({ doing: "Reading files…", thinkingHeading: null })).toBe("Reading files");
    expect(phaseWord({ doing: "Working…", thinkingHeading: "Recalling team preferences" })).toBe("Recalling team preferences");
    expect(phaseWord({ doing: null, thinkingHeading: null })).toBe("Thinking");
  });

  it("holds the latest concrete step instead of snapping back to Thinking between tool calls", () => {
    const steps = [
      { id: "s1", kind: "tool", label: "Reading files…", status: "done" },
      { id: "s2", kind: "tool", label: "Creating release task", status: "done" },
      { id: "s3", kind: "thinking", label: "Weighing options", status: "running" },
    ];
    expect(phaseWord({ doing: "Thinking…", thinkingHeading: null, steps })).toBe("Creating release task");
    const groups = [{ id: "g1", kind: "tool", summary: "Created release task", status: "done", count: 1 }];
    expect(phaseWord({ doing: "Thinking…", thinkingHeading: null, steps: [], groups })).toBe("Created release task");
    expect(phaseWord({ doing: "Running checks…", thinkingHeading: null, steps })).toBe("Running checks");
    expect(phaseWord({ doing: "Thinking…", thinkingHeading: null, steps: [], groups: [] })).toBe("Thinking");
  });

  it("gives helpers a stable identity and a plain status word", () => {
    const a = helperIdentity("sub-1");
    expect(helperIdentity("sub-1")).toEqual(a);
    expect(a.hue).toBeGreaterThanOrEqual(1);
    expect(a.hue).toBeLessThanOrEqual(6);
    expect(helperStatusWord({ status: "done" })).toBe("finished");
    expect(helperStatusWord({ status: "running" })).toBe("working");
    expect(helperStatusWord({ status: "failed" })).toBe("stopped");
  });

  it("routes money, credentials and files to full review", () => {
    expect(approvalNeedsFullReview(approval())).toBe(false);
    expect(approvalNeedsFullReview(approval({ kind: "payment" }))).toBe(true);
    expect(approvalNeedsFullReview(approval({ kind: "secret" }))).toBe(true);
    expect(approvalNeedsFullReview(approval({ amountCents: 1200 }))).toBe(true);
    expect(approvalNeedsFullReview(approval({ files: [{ name: "a.pdf", sha256: "x" }] }))).toBe(true);
  });

  it("assigns approvals and questions to rooms", () => {
    const agents = [{ id: "steward", room: 5 }];
    const list = [approval({ id: 1 }), approval({ id: 2, agent: "steward" }), approval({ id: 3, state: "approved" })];
    expect(roomApprovals(list, agents, 1, 1).map((a) => a.id)).toEqual([1]);
    expect(roomApprovals(list, agents, 5, 1).map((a) => a.id)).toEqual([2]);

    const rows: WorkRow[] = [
      { id: "t1", kind: "task", task: 11, title: "A", who: "x", state: "needs_you", ask: "Pick one?", options: ["Yes", "No"] },
      { id: "t2", kind: "task", task: 12, title: "B", who: "x", state: "needs_you", ask: "Other?", options: ["Ok"], pid: 9 },
      { id: "t3", kind: "task", task: 13, title: "C", who: "x", state: "needs_you", ask: "No options", options: [] },
    ];
    const rooms = [{ id: 7, project: 9 }];
    expect(roomQuestions(rows, rooms, 1, 1).map((q) => q.taskId)).toEqual([11]);
    expect(roomQuestions(rows, rooms, 7, 1).map((q) => q.taskId)).toEqual([12]);
  });
});

describe("thread marks", () => {
  it("folds the recap until asked, rotating its chevron", () => {
    render(
      <WorkedRecap label="Worked for 1m 4s">
        <RecapLine icon="search">Searched 3 options</RecapLine>
      </WorkedRecap>,
    );
    const toggle = screen.getByRole("button", { name: /Worked for 1m 4s/ });
    expect(screen.queryByText("Searched 3 options")).toBeNull();
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText("Searched 3 options")).toBeInTheDocument();
  });

  it("renders a helper chip with its hue disc and status word", () => {
    render(<HelperChip name="Hotels" hue={2} glyph="sun" status="started working" />);
    const chip = screen.getByTestId("helper-chip");
    expect(chip).toHaveTextContent("Hotels");
    expect(chip).toHaveTextContent("started working");
    expect(chip.querySelector("[data-hue='2']")).toHaveStyle({ backgroundColor: "var(--eh-agent-hue-2)" });
  });
});

describe("Needs you card", () => {
  it("approves on Enter and rejects on Esc when focus is not in another field", () => {
    const onApprove = vi.fn();
    const onReject = vi.fn();
    render(
      <div>
        <textarea aria-label="composer" />
        <NeedsYouCard headline="Post the notes" context="Ember · #design" onApprove={onApprove} onReject={onReject} />
      </div>,
    );
    expect(screen.getByText("Needs you")).toBeInTheDocument();
    expect(screen.getByText("or reply to change anything")).toBeInTheDocument();

    fireEvent.keyDown(document.body, { key: "Enter" });
    expect(onApprove).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(onReject).toHaveBeenCalledTimes(1);

    // Typing in the composer keeps Enter for sending and Esc for the composer.
    const field = screen.getByRole("textbox", { name: "composer" });
    fireEvent.keyDown(field, { key: "Enter" });
    fireEvent.keyDown(field, { key: "Escape" });
    expect(onApprove).toHaveBeenCalledTimes(1);
    expect(onReject).toHaveBeenCalledTimes(1);

    // Modified keys never decide.
    fireEvent.keyDown(document.body, { key: "Enter", metaKey: true });
    expect(onApprove).toHaveBeenCalledTimes(1);
  });

  it("never approves full-review asks from a keystroke and offers Review instead", () => {
    const onApprove = vi.fn();
    const onReview = vi.fn();
    render(<NeedsYouCard headline="Pay $612" needsFullReview onApprove={onApprove} onReject={vi.fn()} onReview={onReview} />);
    fireEvent.keyDown(document.body, { key: "Enter" });
    expect(onApprove).not.toHaveBeenCalled();
    expect(screen.queryByTestId("needs-you-approve")).toBeNull();
    fireEvent.click(screen.getByTestId("needs-you-review"));
    expect(onReview).toHaveBeenCalledTimes(1);
  });
});

describe("Question card", () => {
  it("selects with a click or a digit, inverts the number, and sends the chosen option", () => {
    const onAnswer = vi.fn();
    const onDescribe = vi.fn();
    render(
      <QuestionCard
        question="Which hotel?"
        options={["Riverside", "Old Town"]}
        position={{ index: 1, total: 2 }}
        onAnswer={onAnswer}
        onDescribe={onDescribe}
        onSkip={vi.fn()}
      />,
    );
    expect(screen.getByText("1 of 2")).toBeInTheDocument();
    const first = screen.getByTestId("question-option-1");
    fireEvent.click(first);
    expect(first).toHaveAttribute("aria-checked", "true");
    expect(first.querySelector("span")?.className).toContain("bg-[var(--eh-cta)]");

    fireEvent.keyDown(document.body, { key: "2" });
    expect(screen.getByTestId("question-option-2")).toHaveAttribute("aria-checked", "true");
    fireEvent.keyDown(document.body, { key: "Enter" });
    expect(onAnswer).toHaveBeenCalledWith("Old Town");

    fireEvent.click(screen.getByTestId("question-describe"));
    expect(onDescribe).toHaveBeenCalledTimes(1);
  });
});

describe("Ask Home", () => {
  it("opens empty rooms on the greeting, stacked composer and tray; suggestions prefill and never send", async () => {
    const store = createWorkspaceStore({ demoMode: "ask" });
    const sendPrompt = vi.spyOn(store.getState(), "sendPrompt");
    const sendMessage = vi.spyOn(store.getState(), "sendMessage");
    withProviders(<ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />, store);

    expect(screen.getByTestId("ask-home-greeting")).toHaveTextContent("What should we work on?");
    expect(document.querySelector("[data-composer-variant='stacked']")).not.toBeNull();
    expect(screen.getByTestId("ask-home-tray")).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: /Message/ })).toHaveAttribute("placeholder", "Work on anything");

    const suggestion = ASK_SUGGESTIONS[1]!;
    fireEvent.click(screen.getByTestId(`ask-suggestion-${suggestion.id}`));
    expect(store.getState().drafts[1]).toBe(suggestion.text);
    await waitFor(() => expect(screen.getByRole("textbox", { name: /Message/ })).toHaveValue(suggestion.text));
    expect(sendPrompt).not.toHaveBeenCalled();
    expect(sendMessage).not.toHaveBeenCalled();
    expect(store.getState().roomMessages[1] ?? []).toHaveLength(0);
    store.getState().dispose();
  });

  it("renders the remembered 3-pill strip and persists project, device, and Own copy prefs", async () => {
    const store = createWorkspaceStore({ demoMode: "ask" });
    store.setState((s) => ({
      state: {
        ...s.state!,
        rooms: (s.state?.rooms ?? []).map((r) => (r.id === 1 ? { ...r, projectName: "calico-app" } : r)),
        machines: { "office-pc": null },
      },
    }));
    withProviders(<ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />, store);

    expect(await screen.findByTestId("ask-home-target-pills")).toBeInTheDocument();
    expect(screen.getByTestId("new-thread-pill-project")).toHaveTextContent("Any folder");
    expect(screen.getByTestId("new-thread-pill-device")).toHaveTextContent("Cloud");
    const ownCopy = screen.getByTestId("new-thread-pill-worktree");
    expect(ownCopy).toHaveAttribute("aria-pressed", "false");

    fireEvent.click(ownCopy);
    expect(ownCopy).toHaveAttribute("aria-pressed", "true");
    expect(JSON.parse(localStorage.getItem("opensecond:new-thread-prefs") ?? "{}")).toMatchObject({ worktree: true });

    fireEvent.click(screen.getByTestId("new-thread-pill-project"));
    fireEvent.click(await screen.findByRole("menuitem", { name: "calico-app" }));
    expect(screen.getByTestId("new-thread-pill-project")).toHaveTextContent("calico-app");

    fireEvent.click(screen.getByTestId("new-thread-pill-device"));
    expect(await screen.findByRole("menuitem", { name: /Cloud · Always on/ })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("menuitem", { name: /office-pc · On now/ }));
    expect(screen.getByTestId("new-thread-pill-device")).toHaveTextContent("office-pc");
    expect(JSON.parse(localStorage.getItem("opensecond:new-thread-prefs") ?? "{}")).toEqual({
      projectPath: "calico-app",
      deviceId: "office-pc",
      worktree: true,
    });

    fireEvent.click(screen.getByTestId("new-thread-pill-device"));
    fireEvent.click(await screen.findByRole("menuitem", { name: "+ Add a device" }));
    expect(store.getState().route).toEqual({ kind: "machines" });
    store.getState().dispose();
  });

  it("shows the compact composer and the inline approval card in an active thread", () => {
    const store = createWorkspaceStore({ demoMode: "approval" });
    withProviders(<ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />, store);
    expect(screen.queryByTestId("ask-home")).toBeNull();
    expect(document.querySelector("[data-composer-variant='compact']")).not.toBeNull();
    expect(screen.getByTestId("needs-you-card")).toHaveTextContent("Post the release notes to #design-review");

    fireEvent.click(screen.getByTestId("needs-you-approve"));
    return waitFor(() => {
      expect(screen.queryByTestId("needs-you-card")).toBeNull();
      expect(screen.getByTestId("hitl-resolved")).toHaveTextContent("Approved");
      store.getState().dispose();
    });
  });
});

describe("Composer", () => {
  it("turns the send circle into a Stop square while a turn streams", () => {
    const store = createWorkspaceStore({ demoMode: null });
    const interrupt = vi.spyOn(store.getState(), "interruptTurn").mockResolvedValue(undefined);
    withProviders(<Composer roomId={1} roomName="OpenSecond" isWorking voiceSupported />, store);
    expect(screen.queryByTestId("send-message-button")).toBeNull();
    fireEvent.click(screen.getByTestId("stop-turn-button"));
    expect(interrupt).toHaveBeenCalledWith(1);
    store.getState().dispose();
  });
});
