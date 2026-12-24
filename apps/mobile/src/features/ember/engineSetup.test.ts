import { describe, expect, it } from "vitest";
import type { EngineSetupJob, EngineSetupStep } from "@/api";
import { engineLabel, followSetup, outcomeLine, setupIntro, setupTarget, stepIcon } from "./engineSetup";

const steps = (...states: EngineSetupStep["state"][]): EngineSetupStep[] =>
  ["check", "install", "configure", "verify", "finish"].map((id, i) => ({ id, title: id, state: states[i] ?? "todo" }));

const job = (over: Partial<EngineSetupJob>): EngineSetupJob => ({
  jobId: "j1",
  machine: "ws",
  deviceLabel: "Workstation",
  engine: "acp",
  state: "running",
  steps: steps("doing"),
  startedAt: "2026-12-09T10:00:00Z",
  ...over,
});

const missing = {
  model: "gemini-pro",
  why: "Gemini isn't set up on Workstation yet",
  missingEngine: "acp" as const,
  machine: "ws",
  deviceLabel: "Workstation",
  canAutoSetup: true,
};

/** Follows a job through the answers given, one per poll, with no waiting. */
async function follow(answers: EngineSetupJob[]) {
  const seen: EngineSetupJob[] = [];
  const errors: unknown[] = [];
  let polls = 0;
  const run = followSetup({
    start: async () => answers[0]!,
    poll: async () => answers[++polls]!,
    onJob: (next) => seen.push(next),
    onError: (error) => errors.push(error),
    wait: async () => undefined,
  });
  await run.done;
  return { seen, errors, polls };
}

describe("the setup sheet's words", () => {
  it("names the engine and the device plainly", () => {
    expect(engineLabel("acp")).toBe("Gemini");
    expect(engineLabel("claude")).toBe("Claude");
    const target = setupTarget(missing)!;
    expect(setupIntro(target)).toBe(
      "Gemini isn't set up on Workstation yet. OpenSecond can install and configure it automatically — you won't need a terminal.",
    );
  });

  it("offers setup only when Ember can do it, and the other device when there is one", () => {
    expect(setupTarget({ ...missing, canAutoSetup: false })).toBeNull();
    expect(setupTarget({ model: "m", why: "x" })).toBeNull();
    expect(setupTarget(missing)).toEqual({ engine: "acp", machine: "ws", deviceLabel: "Workstation" });
    expect(setupTarget({ ...missing, fallbackMachine: "pc", fallbackLabel: "Home PC" })).toMatchObject({
      fallbackMachine: "pc",
      fallbackLabel: "Home PC",
    });
  });

  it("marks each step by how it stands", () => {
    expect(stepIcon("done")).toBe("checkmark-circle");
    expect(stepIcon("failed")).toBe("close-circle");
    expect(stepIcon("todo")).toBe("ellipse-outline");
    expect(stepIcon("doing")).toBeNull();
  });
});

describe("following a setup", () => {
  it("shows the steps as they go, and stops once ready", async () => {
    const { seen, errors, polls } = await follow([
      job({ steps: steps("doing") }),
      job({ steps: steps("done", "doing") }),
      job({ steps: steps("done", "done", "done", "doing") }),
      job({ state: "ready", steps: steps("done", "done", "done", "done", "done"), finishedAt: "2026-12-09T10:01:00Z" }),
    ]);
    expect(errors).toEqual([]);
    expect(polls).toBe(3);
    expect(seen.map((j) => j.steps.filter((s) => s.state === "done").length)).toEqual([0, 1, 3, 5]);
    expect(outcomeLine(seen.at(-1)!)).toBe("Gemini is ready on Workstation.");
  });

  it("keeps following while it waits on a sign-in, until it is ready", async () => {
    const { seen } = await follow([
      job({}),
      job({ state: "sign_in", signInUrl: "https://example.com/sign-in" }),
      job({ state: "sign_in", signInUrl: "https://example.com/sign-in" }),
      job({ state: "ready" }),
    ]);
    expect(seen.map((j) => j.state)).toEqual(["running", "sign_in", "sign_in", "ready"]);
    expect(outcomeLine(seen[1]!)).toBe("Sign in to finish setting up Gemini.");
  });

  it("stops on a failure with the server's reason", async () => {
    const { seen, polls } = await follow([job({}), job({ state: "failed", message: "Workstation has no internet." }), job({})]);
    expect(polls).toBe(1);
    expect(outcomeLine(seen.at(-1)!)).toBe("Workstation has no internet.");
  });

  it("reports a request that fails, and stops", async () => {
    const errors: unknown[] = [];
    await followSetup({
      start: () => Promise.reject(new Error("Can't reach OpenSecond")),
      poll: async () => job({}),
      onJob: () => undefined,
      onError: (error) => errors.push(error),
    }).done;
    expect(errors).toHaveLength(1);
  });

  it("stops following once cancelled", async () => {
    const seen: EngineSetupJob[] = [];
    let release = () => undefined as void;
    const run = followSetup({
      start: async () => job({}),
      poll: async () => job({ state: "ready" }),
      onJob: (next) => seen.push(next),
      onError: () => undefined,
      wait: () => new Promise<void>((resolve) => (release = resolve)),
    });
    await Promise.resolve();
    await Promise.resolve();
    run.cancel();
    release();
    await run.done;
    expect(seen.map((j) => j.state)).toEqual(["running"]);
  });
});
