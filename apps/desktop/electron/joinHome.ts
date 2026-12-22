import { spawn } from "node:child_process";
import os from "node:os";
import path from "node:path";

import type { AccountJoinHomeResult, AccountLinkedMachine } from "../src/shared/ipc.ts";
import { preferredRelayUrl } from "../src/shared/sealedHome.ts";

export const RUNNER_BINARY_BASE = "opensecond-runner";
export const RUNNER_BIN_ENV = "OPENSECOND_RUNNER_BIN";

/** How long the worker's join may take (the relay, the Home and the account directory). */
const JOIN_TIMEOUT_MS = 90_000;

/**
 * Where this computer's worker program is: inside the app, beside it, `OPENSECOND_RUNNER_BIN`, then
 * where the worker's installer puts it. Failing those, the app fetches its release's copy.
 */
export function findRunnerBinary(options: {
  platform: NodeJS.Platform;
  exePath: string;
  resourcesPath?: string;
  homeDir: string;
  env: Record<string, string | undefined>;
  isExecutableFile: (target: string) => boolean;
}): string | null {
  const ext = options.platform === "win32" ? ".exe" : "";
  const binName = `${RUNNER_BINARY_BASE}${ext}`;
  const exeDir = path.dirname(options.exePath);
  const candidates: string[] = [];
  if (options.platform === "darwin" && exeDir.endsWith(path.join("Contents", "MacOS"))) {
    candidates.push(path.join(exeDir, binName));
  }
  if (options.resourcesPath) {
    candidates.push(path.join(options.resourcesPath, "bin", binName));
  }
  candidates.push(path.join(exeDir, binName));
  const envBin = options.env[RUNNER_BIN_ENV]?.trim();
  if (envBin) candidates.push(envBin);
  if (options.platform === "win32") {
    const localAppData = options.env.LOCALAPPDATA?.trim() || path.join(options.homeDir, "AppData", "Local");
    candidates.push(path.join(localAppData, "Programs", "OpenSecond Runner", "current", binName));
  } else {
    candidates.push(path.join(options.homeDir, ".local", "bin", binName));
  }
  for (const candidate of candidates) {
    if (options.isExecutableFile(candidate)) return candidate;
  }
  return null;
}

export interface RunnerJoinRun {
  ok: boolean;
  stdout: string;
  stderr: string;
}

/** Runs the worker's `join`, giving it the account token on standard input only. */
export type RunnerJoiner = (binary: string, args: readonly string[], token: string) => Promise<RunnerJoinRun>;

export const nodeRunnerJoiner: RunnerJoiner = (binary, args, token) =>
  new Promise((resolve) => {
    let stdout = "";
    let stderr = "";
    let settled = false;
    const finish = (run: RunnerJoinRun) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve(run);
    };
    const child = spawn(binary, [...args], { stdio: ["pipe", "pipe", "pipe"], windowsHide: true });
    const timer = setTimeout(() => {
      child.kill();
      finish({ ok: false, stdout, stderr: `${stderr}\nTimed out joining your Home.` });
    }, JOIN_TIMEOUT_MS);
    child.stdout?.on("data", (chunk: Buffer) => {
      stdout += chunk.toString("utf8");
    });
    child.stderr?.on("data", (chunk: Buffer) => {
      stderr += chunk.toString("utf8");
    });
    child.on("error", (error) => finish({ ok: false, stdout, stderr: error.message }));
    child.on("close", (code) => finish({ ok: code === 0, stdout, stderr }));
    child.stdin?.end(`${token}\n`);
  });

/** The worker's `join` arguments for joining `home` as this computer. */
export function runnerJoinArgs(home: AccountLinkedMachine, machineKeyPath: string, deviceName: string): string[] {
  return [
    "join",
    "--relay-url",
    preferredRelayUrl(home),
    "--home-key",
    home.publicKey,
    "--machine-key",
    machineKeyPath,
    "--device-name",
    deviceName,
  ];
}

/** The last line the worker printed about its failure, without its own prefixes. */
export function joinFailure(run: RunnerJoinRun): string {
  const lines = `${run.stderr}\n${run.stdout}`
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
  const last = lines.at(-1) ?? "";
  const cleaned = last.replace(/^(error|opensecond-runner):\s*/i, "");
  return cleaned || "This computer couldn't join your Home. Try again.";
}

/** This computer's name for the Home's device list. */
export function deviceName(): string {
  const host = os
    .hostname()
    .replace(/\.local$/i, "")
    .trim();
  return host.slice(0, 60) || "This computer";
}

/**
 * After this computer is linked to the account as a Device of `home`, runs the worker's `join` so
 * the Home can run work here, through the relay. Without the worker program the link stands and
 * the result says what is left.
 */
export async function joinHomeAsDevice(options: {
  home: AccountLinkedMachine;
  token: string;
  machineKeyPath: string;
  /** The worker program: found on this computer, or fetched for this app's release. */
  resolveRunner: () => Promise<string | null>;
  joiner?: RunnerJoiner;
  name?: string;
}): Promise<AccountJoinHomeResult> {
  let binary: string | null;
  try {
    binary = await options.resolveRunner();
  } catch (err) {
    const why = err instanceof Error ? err.message : "";
    return {
      status: "linked",
      message: `This computer is a Device of ${options.home.name}, but nothing runs here yet. ${why}`.trim(),
    };
  }
  if (!binary) {
    return {
      status: "linked",
      message: `This computer is a Device of ${options.home.name}, but nothing runs here yet.`,
    };
  }
  const joiner = options.joiner ?? nodeRunnerJoiner;
  const run = await joiner(binary, runnerJoinArgs(options.home, options.machineKeyPath, options.name ?? deviceName()), options.token);
  if (!run.ok) {
    return { status: "failed", message: joinFailure(run) };
  }
  const named = /Joined your Home as ([A-Za-z0-9_-]+)/.exec(run.stdout)?.[1];
  return {
    status: "joined",
    message: `This computer joined ${options.home.name}.`,
    ...(named ? { workerName: named } : {}),
  };
}
