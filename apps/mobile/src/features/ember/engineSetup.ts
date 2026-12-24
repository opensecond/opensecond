/**
 * Setting up Gemini or Claude on a device for you, from the model picker: what the sheet says, and the job followed
 * until it is ready, needs a sign-in, or failed. Kept pure for the tests; EngineSetupSheet.tsx draws it.
 */

import type { EngineName, EngineSetupJob, EngineSetupStepState, UnavailableModel } from "@/api";
import type { IconName } from "@/ui";

/** How often the job is asked how it stands. */
export const SETUP_POLL_MS = 1200;

/** The engine, by the name people know it by. */
export function engineLabel(engine: EngineName): string {
  return engine === "acp" ? "Gemini" : "Claude";
}

/** A model that Ember can set up on its device: what the sheet needs of it. */
export interface SetupTarget {
  engine: EngineName;
  machine: string;
  deviceLabel: string;
  fallbackMachine?: string;
  fallbackLabel?: string;
}

/** The setup an unavailable model offers; none when Ember can't do it for you. */
export function setupTarget(model: UnavailableModel | null | undefined): SetupTarget | null {
  if (!model?.canAutoSetup || !model.missingEngine || !model.machine) return null;
  return {
    engine: model.missingEngine,
    machine: model.machine,
    deviceLabel: model.deviceLabel?.trim() || "this device",
    ...(model.fallbackMachine
      ? { fallbackMachine: model.fallbackMachine, fallbackLabel: model.fallbackLabel?.trim() || "another device" }
      : {}),
  };
}

/** The sheet's opening lines. */
export function setupIntro(target: SetupTarget): string {
  return (
    `${engineLabel(target.engine)} isn't set up on ${target.deviceLabel} yet. ` +
    "OpenSecond can install and configure it automatically — you won't need a terminal."
  );
}

/** The mark beside a step. */
export function stepIcon(state: EngineSetupStepState): IconName | null {
  switch (state) {
    case "done":
      return "checkmark-circle";
    case "failed":
      return "close-circle";
    case "skipped":
      return "remove-circle-outline";
    case "todo":
      return "ellipse-outline";
    case "doing":
      return null; // a spinner
  }
}

/** Whether the job still has something to do on its own (or after the owner signs in). */
export function stillGoing(job: EngineSetupJob): boolean {
  return job.state === "running" || job.state === "sign_in";
}

/** What the sheet says when a job ends: a success line, or why it failed. */
export function outcomeLine(job: EngineSetupJob): string | null {
  if (job.state === "ready") return job.message?.trim() || `${engineLabel(job.engine)} is ready on ${job.deviceLabel}.`;
  if (job.state === "failed") return job.message?.trim() || `Ember couldn't set up ${engineLabel(job.engine)} on ${job.deviceLabel}.`;
  if (job.state === "sign_in") return job.message?.trim() || `Sign in to finish setting up ${engineLabel(job.engine)}.`;
  return null;
}

export interface SetupFollowOptions {
  start: () => Promise<EngineSetupJob>;
  poll: (job: EngineSetupJob) => Promise<EngineSetupJob>;
  /** Each answer, the first one too. */
  onJob: (job: EngineSetupJob) => void;
  /** A request failed: the following stops. */
  onError: (error: unknown) => void;
  every?: number;
  wait?: (ms: number) => Promise<void>;
}

/** Starts the job and follows it until it is ready or failed; `cancel` stops following (the sheet closed). */
export function followSetup(options: SetupFollowOptions): { done: Promise<void>; cancel: () => void } {
  const every = options.every ?? SETUP_POLL_MS;
  const wait = options.wait ?? ((ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms)));
  let cancelled = false;
  const done = (async () => {
    try {
      let job = await options.start();
      if (cancelled) return;
      options.onJob(job);
      while (stillGoing(job)) {
        await wait(every);
        if (cancelled) return;
        job = await options.poll(job);
        if (cancelled) return;
        options.onJob(job);
      }
    } catch (error) {
      if (!cancelled) options.onError(error);
    }
  })();
  return {
    done,
    cancel: () => {
      cancelled = true;
    },
  };
}
