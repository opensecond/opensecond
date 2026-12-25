import { describe, expect, it } from "vitest";
import type { StoryIssue, TeammateRingSummary } from "./rings";
import { openTeammateStory, stepStory, storyConfirmationText } from "./storyModel";

const makeIssue = (taskId: number, state: StoryIssue["state"], teammateId: string): StoryIssue => ({
  taskId,
  key: `T-${taskId}`,
  title: `Issue ${taskId}`,
  body: "Details",
  state,
  teammateId,
  teammateName: teammateId,
  role: teammateId === "maya" ? "coder" : "scout",
  threadRoom: null,
  chatRoom: 10,
  decision: null,
  options: state === "needs" ? [{ label: "Done", choiceValue: "Done", recommended: true }] : [],
});

const summary = (agentId: string, issues: StoryIssue[]): TeammateRingSummary => ({
  agentId,
  name: agentId,
  role: agentId === "maya" ? "coder" : "scout",
  room: 10,
  issues,
  needsCount: issues.filter((i) => i.state === "needs").length,
  movingCount: issues.filter((i) => i.state === "moving").length,
  pausedCount: issues.filter((i) => i.state === "paused").length,
  waitingCount: issues.filter((i) => i.state === "waiting").length,
  signature: issues.map((i) => `${i.taskId}:${i.state}`).join("|"),
  spokenLabel: agentId,
});

describe("story navigation model", () => {
  it("opens only teammates with open issues", () => {
    const maya = summary("maya", [makeIssue(1, "needs", "maya"), makeIssue(2, "moving", "maya")]);
    const sam = summary("sam", []);
    const map = new Map([
      ["maya", maya],
      ["sam", sam],
    ]);
    expect(openTeammateStory("sam", map)).toBeNull();
    expect(openTeammateStory("missing", map)).toBeNull();
    expect(openTeammateStory("maya", map)).toMatchObject({ teammateId: "maya", index: 0 });
  });

  it("steps backward clamping at 0, steps forward across issues, then jumps to the next teammate needing you", () => {
    const maya = summary("maya", [makeIssue(1, "needs", "maya"), makeIssue(2, "moving", "maya")]);
    const theo = summary("theo", [makeIssue(3, "moving", "theo")]);
    const elena = summary("elena", [makeIssue(4, "needs", "elena")]);
    const ordered = [maya, theo, elena];

    const s0 = openTeammateStory("maya", new Map(ordered.map((t) => [t.agentId, t])))!;
    expect(stepStory(s0, -1, ordered)!.index).toBe(0);

    const s1 = stepStory(s0, 1, ordered)!;
    expect(s1).toMatchObject({ teammateId: "maya", index: 1 });

    // Skips Theo (nothing waiting on owner) and jumps straight to Elena.
    const s2 = stepStory(s1, 1, ordered)!;
    expect(s2).toMatchObject({ teammateId: "elena", index: 0 });

    // Closes once nobody else waits on owner.
    expect(stepStory(s2, 1, ordered)).toBeNull();
  });

  it("formats calm confirmation lines", () => {
    expect(storyConfirmationText("Send it")).toBe("Done.");
    expect(storyConfirmationText("Leave it")).toBe("On hold until you say so.");
    expect(storyConfirmationText("Approve")).toBe("Approved.");
    expect(storyConfirmationText("Option B")).toBe("Got it — Option B.");
  });
});
