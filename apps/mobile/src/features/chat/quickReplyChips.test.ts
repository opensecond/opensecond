import { describe, expect, it } from "vitest";
import type { ChatMsg } from "@/api";
import { quickRepliesOf, quickReplyText } from "./quickReplyChips";

const older: ChatMsg = {
  id: 1,
  mine: false,
  time: "1m",
  at: "2026-01-01T00:00:00Z",
  text: "Group by area?",
  suggestedReplies: [{ label: "Yes" }],
};
const yours: ChatMsg = { id: 2, mine: true, time: "1m", at: "2026-01-01T00:01:00Z", text: "Yes" };
const latest: ChatMsg = {
  id: 3,
  mine: false,
  time: "now",
  at: "2026-01-01T00:02:00Z",
  text: "Ship it?",
  suggestedReplies: [{ label: "Ship it" }],
};

describe("quick replies", () => {
  it("show only under the newest message, an answer that offered some", () => {
    expect(quickRepliesOf([older, yours, latest], false)?.id).toBe(3);
    expect(quickRepliesOf([older, yours], false)).toBeNull();
    expect(quickRepliesOf([older, yours, { ...latest, suggestedReplies: [] }], false)).toBeNull();
    expect(quickRepliesOf([{ ...latest, event: true }], false)).toBeNull();
    expect(quickRepliesOf(undefined, false)).toBeNull();
  });

  it("hide while something of yours is on its way", () => {
    expect(quickRepliesOf([older, yours, latest], true)).toBeNull();
  });

  it("send the chip's message, else its label", () => {
    expect(quickReplyText({ label: "Not yet", message: "Not yet, hold it" })).toBe("Not yet, hold it");
    expect(quickReplyText({ label: "Yes", message: " " })).toBe("Yes");
    expect(quickReplyText({ label: "Yes" })).toBe("Yes");
  });
});
