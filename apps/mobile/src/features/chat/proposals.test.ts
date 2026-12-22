import { describe, expect, it } from "vitest";
import { proposalLabel, proposalLine, proposalSubtitle } from "./proposals";

const base = { id: 1, kind: "task", title: "Tidy", summary: "Group the fixes.", state: "proposed" } as const;

describe("proposal cards", () => {
  it("show the scope, else the summary", () => {
    expect(proposalLine({ ...base, scope: "Docs only" })).toBe("Docs only");
    expect(proposalLine({ ...base, scope: "  " })).toBe("Group the fixes.");
    expect(proposalLine(base)).toBe("Group the fixes.");
  });

  it("say whether they would start a thread or a routine", () => {
    expect(proposalLabel(base)).toBe("PROPOSED THREAD");
    expect(proposalLabel({ ...base, kind: "routine" })).toBe("PROPOSED ROUTINE");
  });
});

describe("proposalSubtitle", () => {
  it("says what starting it makes, in sentence case, with when it would be done", () => {
    expect(proposalSubtitle(base)).toBe("Proposed thread");
    expect(proposalSubtitle({ ...base, kind: "routine", eta: "about 10 minutes" })).toBe("Proposed routine · about 10 minutes");
  });
});
