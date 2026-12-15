import { describe, expect, it } from "vitest";
import type { AgentRow } from "@/api";
import { agentInitial, liveAgentLabel, liveRowText, workingAgentsAnywhere, workingRosterIds } from "./liveAgents";

const agents = [{ id: "analyst", name: "Analyst" }] as unknown as AgentRow[];

describe("live agent labels", () => {
  it("names the assistant by the name the app gives it, whatever the server calls it", () => {
    expect(liveAgentLabel({ agentId: "main", agentName: "Main" }, { assistant: "Your assistant" })).toEqual({
      id: "main",
      name: "Your assistant",
      assistant: true,
    });
    expect(liveAgentLabel(null, { assistant: "Sage" }).name).toBe("Sage");
  });

  it("reads an unnamed own turn as the Channel's own Agent", () => {
    const label = liveAgentLabel({ agentId: null }, { assistant: "Your assistant", ownAgent: "analyst", agents });
    expect(label).toEqual({ id: "analyst", name: "Analyst", assistant: false });
  });

  it("prefers the turn's own name, then the roster's, then the Agents list, then the id", () => {
    const names = { assistant: "Your assistant", agents, roster: [{ agent: "analyst", name: "Research Analyst" }] };
    expect(liveAgentLabel({ agentId: "analyst", agentName: "Lead Analyst" }, names).name).toBe("Lead Analyst");
    expect(liveAgentLabel({ agentId: "analyst" }, names).name).toBe("Research Analyst");
    expect(liveAgentLabel({ agentId: "analyst" }, { assistant: "x", agents }).name).toBe("Analyst");
    expect(liveAgentLabel({ agentId: "release-ops" }, { assistant: "x" }).name).toBe("release-ops");
  });

  it("says the Agent, then what it does", () => {
    expect(liveRowText("Research Analyst", "Reading files")).toBe("Research Analyst · Reading files");
    expect(agentInitial(" release ops")).toBe("R");
    expect(agentInitial("")).toBe("?");
  });

  it("maps working keys to roster ids and collects who works anywhere", () => {
    expect([...workingRosterIds(["assistant", "analyst"], null)]).toEqual(["main", "analyst"]);
    expect([...workingRosterIds(["assistant"], "scribe")]).toEqual(["scribe"]);
    expect([...workingAgentsAnywhere([{ working: ["main", "analyst"] }, { working: ["analyst"] }, {}])]).toEqual(["main", "analyst"]);
  });
});
