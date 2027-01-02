import { spawn, spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import path, { posix, win32 } from "node:path";
import type { HutKeepLit, HutPairResult, HutStatusSnapshot } from "../src/shared/ipc.ts";
import { buildClaudeSearchPath, detectLocalClaudeBinary, resolveUserShellPath } from "./claudeCli.ts";
import { hutHoldsData, migrateLegacyHutData, nodeHutMigrationFs, type HutMigrationFs, type HutMigrationResult } from "./hutMigration.ts";

export const DEFAULT_RUNNER_PORT = 18990;
export const EXTRA_RUNNER_PORTS = 20;
export const SERVER_BINARY_BASE = "opensecond-server";
export const SERVER_BIN_ENV = "OPENSECOND_SERVER_BIN";

export interface RunnerPaths {
  dataDir: string;
  databasePath: string;
  machineKeyPath: string;
  secretsDir: string;
  statePath: string;
  logPath: string;
  homeDir?: string;
  launchAgentPath?: string;
  systemdUnitPath?: string;
}

export interface RunnerStateFile {
  port?: number;
  server?: string;
  pid?: number;
  keep?: Partial<HutKeepLit>;
  accounts?: string[];
  moves?: boolean;
}

export interface SpawnedProcess {
  pid: number;
  hasExited: () => boolean;
  kill: (signal?: NodeJS.Signals) => void;
}

export interface CommandResult {
  ok: boolean;
  stdout: string;
  stderr: string;
}

export interface ProcessRunner {
  spawnDetachedLog: (program: string, args: string[], cwd: string, env: Record<string, string>, logPath: string) => SpawnedProcess;
  runSync: (program: string, args: string[], cwd?: string, env?: Record<string, string>) => CommandResult;
  terminatePid: (pid: number) => void;
  isPidAlive: (pid: number) => boolean;
}

export interface LoopbackProber {
  checkHealth: (port: number) => Promise<boolean>;
  probeMachineId: (port: number) => Promise<string | null>;
}

export interface SidecarFs {
  exists: (target: string) => boolean;
  isExecutableFile: (target: string) => boolean;
  ensureDirPrivate: (dir: string) => void;
  ensureFilePrivate: (filePath: string) => void;
  readText: (filePath: string) => string | null;
  writeTextPrivate: (filePath: string, content: string) => void;
  removeFile?: (filePath: string) => void;
}

/** The names the local hut's folders, database and Keep Lit services go by. */
export interface RunnerNames {
  /** The folder under Application Support / LOCALAPPDATA. */
  appDir: string;
  /** The folder under the XDG data and state folders. */
  xdgDir: string;
  database: string;
  launchLabel: string;
  systemdUnit: string;
}

export const RUNNER_NAMES: RunnerNames = {
  appDir: "OpenSecond",
  xdgDir: "opensecond",
  database: "opensecond.db",
  launchLabel: "ai.opensecond.hut",
  systemdUnit: "opensecond-hut.service",
};

/** The names before the rename (Emberhut is now OpenSecond): where an existing install's hut keeps its data. */
export const LEGACY_RUNNER_NAMES: RunnerNames = {
  appDir: "Emberhut",
  xdgDir: "emberhut",
  database: "emberhut.db",
  launchLabel: "com.emberhut.hut",
  systemdUnit: "emberhut-hut.service",
};

/** Resolves ADR 0030 data, database, secrets, state, and log paths for the host OS (`names`: the current ones by default). */
export function resolveRunnerPaths(
  platform: NodeJS.Platform,
  homeDir: string,
  env: Record<string, string | undefined>,
  names: RunnerNames = RUNNER_NAMES,
): RunnerPaths {
  const path = platform === "win32" ? win32 : posix;
  const xdg = (name: string, fallbackParts: string[]): string => {
    const val = env[name];
    if (val && path.isAbsolute(val)) return val;
    return path.join(homeDir, ...fallbackParts);
  };

  let dataDir: string;
  let logPath: string;

  let launchAgentPath: string | undefined;
  let systemdUnitPath: string | undefined;

  if (platform === "darwin") {
    dataDir = path.join(homeDir, "Library", "Application Support", names.appDir, "Hut");
    logPath = path.join(homeDir, "Library", "Logs", names.appDir, "hut.log");
    launchAgentPath = path.join(homeDir, "Library", "LaunchAgents", `${names.launchLabel}.plist`);
  } else if (platform === "win32") {
    const localAppData = env.LOCALAPPDATA && path.isAbsolute(env.LOCALAPPDATA) ? env.LOCALAPPDATA : path.join(homeDir, "AppData", "Local");
    const root = path.join(localAppData, names.appDir);
    dataDir = path.join(root, "Hut");
    logPath = path.join(root, "Logs", "hut.log");
  } else {
    dataDir = path.join(xdg("XDG_DATA_HOME", [".local", "share"]), names.xdgDir, "hut");
    logPath = path.join(xdg("XDG_STATE_HOME", [".local", "state"]), names.xdgDir, "hut.log");
    systemdUnitPath = path.join(xdg("XDG_CONFIG_HOME", [".config"]), "systemd", "user", names.systemdUnit);
  }

  return {
    dataDir,
    databasePath: path.join(dataDir, names.database),
    machineKeyPath: path.join(dataDir, "machine.key"),
    secretsDir: path.join(dataDir, "secrets"),
    statePath: path.join(dataDir, "hut.json"),
    logPath,
    homeDir,
    launchAgentPath,
    systemdUnitPath,
  };
}

/** Builds a merged PATH string so GUI-launched sidecars locate developer tools and CLIs cleanly. */
export function buildSidecarPathEnv(
  platform: NodeJS.Platform,
  homeDir: string,
  currentPath: string | undefined,
  extraPath?: string | null,
): string {
  return buildClaudeSearchPath({
    platform,
    homeDir,
    currentPath: currentPath ?? "",
    shellPath: extraPath,
  });
}

function escapeXml(value: string): string {
  return value.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;").replace(/'/g, "&apos;");
}

function quoteSystemdArg(value: string): string {
  return `"${value.replace(/\\/g, "\\\\").replace(/"/g, '\\"').replace(/%/g, "%%").replace(/\$/g, "$$")}"`;
}

/** Formats the macOS launchd plist for Keep Lit (`ai.opensecond.hut`). */
export function buildLaunchAgentPlist(params: {
  binary: string;
  args: readonly string[];
  dataDir: string;
  logPath: string;
  pathEnv: string;
  atLogin: boolean;
}): string {
  const programArgs = [params.binary, ...params.args].map((arg) => `    <string>${escapeXml(arg)}</string>`).join("\n");
  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>ai.opensecond.hut</string>
  <key>ProgramArguments</key><array>
${programArgs}
  </array>
  <key>WorkingDirectory</key><string>${escapeXml(params.dataDir)}</string>
  <key>EnvironmentVariables</key><dict>
    <key>PATH</key><string>${escapeXml(params.pathEnv)}</string>
  </dict>
  <key>RunAtLoad</key>${params.atLogin ? "<true/>" : "<false/>"}
  <key>KeepAlive</key>${params.atLogin ? "<true/>" : "<false/>"}
  <key>Umask</key><integer>63</integer>
  <key>ExitTimeOut</key><integer>240</integer>
  <key>StandardOutPath</key><string>${escapeXml(params.logPath)}</string>
  <key>StandardErrorPath</key><string>${escapeXml(params.logPath)}</string>
</dict>
</plist>
`;
}

/** Formats the Linux systemd user unit for Keep Lit (`opensecond-hut.service`). */
export function buildSystemdUnit(params: {
  binary: string;
  args: readonly string[];
  dataDir: string;
  logPath: string;
  pathEnv: string;
}): string {
  const cmd = [params.binary, ...params.args].map(quoteSystemdArg).join(" ");
  return `[Unit]
Description=OpenSecond personal server
After=network.target

[Service]
Type=simple
ExecStart=${cmd}
WorkingDirectory=${params.dataDir}
Environment=${quoteSystemdArg(`PATH=${params.pathEnv}`)}
UMask=0077
Restart=on-failure
RestartSec=2
KillMode=mixed
TimeoutStopSec=240
StandardOutput=append:${params.logPath}
StandardError=append:${params.logPath}

[Install]
WantedBy=default.target
`;
}

/** Builds a percent-encoded `sqlite://` URL for local hut database startup. */
export function databaseUrlFromPath(dbPath: string): string {
  const bytes = Buffer.from(dbPath, "utf8");
  let out = "sqlite://";
  for (const byte of bytes) {
    const ch = String.fromCharCode(byte);
    // Match DatabaseUrl::from_path in opensecond-db, including the Windows drive colon.
    if (/[A-Za-z0-9/._~-]/.test(ch)) {
      out += ch;
    } else {
      out += `%${byte.toString(16).toUpperCase().padStart(2, "0")}`;
    }
  }
  return out;
}

function isLoopbackUrl(rawUrl: string): boolean {
  try {
    const parsed = new URL(rawUrl);
    const host = parsed.hostname.toLowerCase();
    return host === "127.0.0.1" || host === "localhost" || host === "::1" || host === "[::1]";
  } catch {
    return false;
  }
}

/**
 * Whether the bundled local server should start silently on Electron app launch: only for someone who already works
 * on this computer's own server. A first launch starts nothing — onboarding asks where the workspace should live, so
 * a person joining an existing Home from a second computer never lands in an accidental blank local one.
 */
export function shouldAutoStartLocalServer(options: {
  hasBinary: boolean;
  savedServerUrls: readonly string[];
  env: Record<string, string | undefined>;
}): boolean {
  if (!options.hasBinary) return false;
  if (options.env.OPENSECOND_DISABLE_AUTO_START === "1") return false;
  return options.savedServerUrls.some(isLoopbackUrl);
}

/** Searches bundle, resources, executable directory, and `OPENSECOND_SERVER_BIN` in ADR 0030 order. */
export function findServerBinary(options: {
  platform: NodeJS.Platform;
  exePath: string;
  resourcesPath?: string;
  env: Record<string, string | undefined>;
  isExecutableFile: (target: string) => boolean;
}): string | null {
  const ext = options.platform === "win32" ? ".exe" : "";
  const path = options.platform === "win32" ? win32 : posix;
  const binName = `${SERVER_BINARY_BASE}${ext}`;
  const candidates: string[] = [];

  // 1. Inside macOS .app/Contents/MacOS/ or resources/bin/
  const exeDir = path.dirname(options.exePath);
  if (options.platform === "darwin" && exeDir.endsWith(path.join("Contents", "MacOS"))) {
    candidates.push(path.join(exeDir, binName));
  }
  if (options.resourcesPath) {
    candidates.push(path.join(options.resourcesPath, "bin", binName));
  }
  // 2. Beside executable
  candidates.push(path.join(exeDir, binName));
  // 3. Explicit environment override
  const envBin = options.env[SERVER_BIN_ENV]?.trim();
  if (envBin) {
    candidates.push(envBin);
  }

  for (const candidate of candidates) {
    if (options.isExecutableFile(candidate)) return candidate;
  }
  return null;
}

const CODE_RE = /\b([A-Z0-9]{4}-[A-Z0-9]{4})\b/;

/** Parses `opensecond-server pair --json` stdout or legacy plain-text pairing output. */
export function parsePairOutput(stdout: string): HutPairResult | null {
  for (const line of stdout.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    if (trimmed.startsWith("{")) {
      try {
        const parsed = JSON.parse(trimmed) as { code?: unknown; expiresAt?: unknown };
        if (typeof parsed.code === "string" && parsed.code.trim().length > 0) {
          return {
            code: parsed.code.trim(),
            expiresAt: typeof parsed.expiresAt === "string" ? parsed.expiresAt : undefined,
          };
        }
      } catch {
        // Fall through to plain-text scan
      }
    }
    const match = CODE_RE.exec(trimmed);
    if (match?.[1]) {
      return { code: match[1] };
    }
  }
  return null;
}

export const nodeSidecarFs: SidecarFs = {
  exists: (target) => fs.existsSync(target),
  isExecutableFile: (target) => {
    try {
      const stat = fs.statSync(target);
      if (!stat.isFile()) return false;
      if (process.platform === "win32") return target.toLowerCase().endsWith(".exe");
      return (stat.mode & 0o111) !== 0;
    } catch {
      return false;
    }
  },
  ensureDirPrivate: (dir) => {
    fs.mkdirSync(dir, { recursive: true, mode: 0o700 });
  },
  ensureFilePrivate: (filePath) => {
    if (!fs.existsSync(filePath)) {
      const fd = fs.openSync(filePath, "a", 0o600);
      fs.closeSync(fd);
    }
  },
  readText: (filePath) => {
    try {
      return fs.readFileSync(filePath, "utf8");
    } catch {
      return null;
    }
  },
  writeTextPrivate: (filePath, content) => {
    const tmp = `${filePath}.tmp`;
    fs.writeFileSync(tmp, content, { encoding: "utf8", mode: 0o600 });
    fs.renameSync(tmp, filePath);
  },
  removeFile: (filePath) => {
    fs.rmSync(filePath, { force: true });
  },
};

export const nodeProcessRunner: ProcessRunner = {
  spawnDetachedLog: (program, args, cwd, env, logPath) => {
    fs.mkdirSync(path.dirname(logPath), { recursive: true, mode: 0o700 });
    const outFd = fs.openSync(logPath, "a", 0o600);
    const child = spawn(program, args, {
      cwd,
      env: { ...process.env, ...env },
      detached: process.platform !== "win32",
      windowsHide: true,
      stdio: ["ignore", outFd, outFd],
    });
    fs.closeSync(outFd);
    let exited = false;
    child.once("exit", () => {
      exited = true;
    });
    child.unref();
    return {
      pid: child.pid ?? 0,
      hasExited: () => exited,
      kill: (signal = "SIGTERM") => {
        try {
          if (child.pid) process.kill(child.pid, signal);
        } catch {
          // Already gone
        }
      },
    };
  },
  runSync: (program, args, cwd, env) => {
    const res = spawnSync(program, args, {
      cwd,
      env: env ? { ...process.env, ...env } : process.env,
      windowsHide: true,
      encoding: "utf8",
      timeout: 10_000,
    });
    return {
      ok: res.status === 0,
      stdout: res.stdout ?? "",
      stderr: res.stderr ?? "",
    };
  },
  terminatePid: (pid) => {
    if (pid <= 0) return;
    if (process.platform === "win32") {
      spawnSync("taskkill.exe", ["/PID", String(pid), "/T", "/F"], { windowsHide: true });
      return;
    }
    try {
      process.kill(pid, "SIGTERM");
    } catch {
      // Already exited
    }
  },
  isPidAlive: (pid) => {
    if (pid <= 0) return false;
    try {
      process.kill(pid, 0);
      return true;
    } catch {
      return false;
    }
  },
};

export const fetchLoopbackProber: LoopbackProber = {
  checkHealth: async (port) => {
    try {
      const controller = new AbortController();
      const timer = setTimeout(() => controller.abort(), 1200);
      const res = await fetch(`http://127.0.0.1:${port}/health`, { signal: controller.signal });
      clearTimeout(timer);
      if (!res.ok) return false;
      const body = (await res.json()) as { ok?: unknown };
      return body.ok === true;
    } catch {
      return false;
    }
  },
  probeMachineId: async (port) => {
    try {
      const controller = new AbortController();
      const timer = setTimeout(() => controller.abort(), 1200);
      const nonce = crypto.randomBytes(32).toString("base64url");
      const res = await fetch(`http://127.0.0.1:${port}/api/connect/probe?nonce=${encodeURIComponent(nonce)}&kind=local`, {
        signal: controller.signal,
      });
      clearTimeout(timer);
      if (!res.ok) return null;
      const body = (await res.json()) as { id?: unknown };
      return typeof body.id === "string" ? body.id : null;
    } catch {
      return null;
    }
  },
};

export interface RunnerSidecarOptions {
  platform: NodeJS.Platform;
  paths: RunnerPaths;
  binaryPath: string | null;
  runner: ProcessRunner;
  prober: LoopbackProber;
  fs: SidecarFs;
  basePort?: number;
  startTimeoutMs?: number;
  stopTimeoutMs?: number;
  pollIntervalMs?: number;
  serviceDisabled?: boolean;
  onLoginItemChange?: (openAtLogin: boolean) => void;
  resolveShellPath?: () => string | null;
  resolveAgentCommand?: (pathEnv: string) => string;
  /** Where the hut kept its data before the rename (`resolveRunnerPaths(..., LEGACY_RUNNER_NAMES)`): moved once on first start. */
  legacyPaths?: RunnerPaths;
  migrationFs?: HutMigrationFs;
}

/** Manages the local `opensecond-server` sidecar lifecycle per ADR 0030 and ADR 0036. */
export class RunnerSidecar {
  private child: SpawnedProcess | null = null;
  private activePort: number | null = null;
  private lastError: string | null = null;
  private opLock: Promise<void> = Promise.resolve();
  private legacyDone = false;
  private restoreKeepLit = false;
  /** What the one-time move from the pre-rename folder did, for logs and tests. */
  lastMigration: HutMigrationResult | null = null;

  constructor(private readonly options: RunnerSidecarOptions) {}

  private readStateAt(statePath: string): RunnerStateFile {
    const raw = this.options.fs.readText(statePath);
    if (!raw) return {};
    try {
      return JSON.parse(raw) as RunnerStateFile;
    } catch {
      return {};
    }
  }

  /** Whether a hut (anything answering `/health` and the connect probe) is on `port`. */
  private async hutAnswers(port: number): Promise<boolean> {
    if (!(await this.options.prober.checkHealth(port))) return false;
    return (await this.options.prober.probeMachineId(port)) !== null;
  }

  private async waitUntil(done: () => boolean | Promise<boolean>): Promise<boolean> {
    const deadline = Date.now() + (this.options.stopTimeoutMs ?? 15_000);
    const pollMs = this.options.pollIntervalMs ?? 200;
    while (Date.now() < deadline) {
      if (await done()) return true;
      await new Promise((resolve) => setTimeout(resolve, pollMs));
    }
    return done();
  }

  /** Takes the pre-rename Keep Lit service down and off (its launch agent or unit points at the old app and folder). */
  private retireLegacyService(legacy: RunnerPaths): void {
    if (this.options.platform === "darwin" && legacy.launchAgentPath && this.options.fs.exists(legacy.launchAgentPath)) {
      const uid = typeof process.getuid === "function" ? process.getuid() : 501;
      const label = path.basename(legacy.launchAgentPath, ".plist");
      this.options.runner.runSync("/bin/launchctl", ["bootout", `gui/${uid}/${label}`]);
      this.options.fs.removeFile?.(legacy.launchAgentPath);
      return;
    }
    if (this.options.platform === "linux" && legacy.systemdUnitPath && this.options.fs.exists(legacy.systemdUnitPath)) {
      const unit = path.basename(legacy.systemdUnitPath);
      this.options.runner.runSync("systemctl", ["--user", "disable", "--now", unit]);
      this.options.fs.removeFile?.(legacy.systemdUnitPath);
      this.options.runner.runSync("systemctl", ["--user", "daemon-reload"]);
    }
  }

  /**
   * Once per app run, before the first start: when the hut's folder from before the rename holds a machine and the
   * current one doesn't, stops the old hut (its Keep Lit service, or the process the old app left running) and copies
   * its data across (hutMigration.ts). Returns why the hut must not start yet, or null. The machine's key moves with
   * its data, so the machine keeps its id and its paired devices.
   */
  private async moveLegacyHut(): Promise<string | null> {
    const legacy = this.options.legacyPaths;
    if (!legacy || this.legacyDone) return null;
    const fsOps = this.options.migrationFs ?? nodeHutMigrationFs;
    if (!hutHoldsData(legacy, fsOps) || hutHoldsData(this.options.paths, fsOps)) {
      this.legacyDone = true;
      return null;
    }

    this.retireLegacyService(legacy);
    const legacyState = this.readStateAt(legacy.statePath);
    const port = legacyState.port ?? this.options.basePort ?? DEFAULT_RUNNER_PORT;
    if (await this.hutAnswers(port)) {
      const pid = legacyState.pid;
      // Only a process the old state file names, while a hut answers on the old port, is the old hut.
      if (pid && pid > 0 && this.options.runner.isPidAlive(pid)) {
        this.options.runner.terminatePid(pid);
      }
      const stopped = await this.waitUntil(async () => !(await this.hutAnswers(port)));
      if (!stopped) {
        return `The local server from before the rename is still running on port ${port}. Quit it, then start again: its data in ${legacy.dataDir} moves once it has stopped.`;
      }
    }

    const result = migrateLegacyHutData({ legacy, current: this.options.paths, fsImpl: fsOps });
    this.lastMigration = result;
    if (result.status === "failed") {
      return `Could not move the local server's data from ${result.from} to ${result.to}: ${result.error}`;
    }
    this.legacyDone = true;
    if (result.status === "migrated") {
      this.writeState({ pid: undefined });
      const keep = this.readState().keep;
      this.restoreKeepLit = Boolean(keep?.whenClosed || keep?.atLogin);
    }
    return null;
  }

  private serialize<T>(fn: () => Promise<T>): Promise<T> {
    const next = this.opLock.then(fn, fn);
    this.opLock = next.then(
      () => undefined,
      () => undefined,
    );
    return next;
  }

  private readState(): RunnerStateFile {
    return this.readStateAt(this.options.paths.statePath);
  }

  private writeState(patch: RunnerStateFile): void {
    const current = this.readState();
    const merged: RunnerStateFile = { ...current, ...patch };
    this.options.fs.ensureDirPrivate(this.options.paths.dataDir);
    this.options.fs.writeTextPrivate(this.options.paths.statePath, JSON.stringify(merged, null, 2));
  }

  private localMachineId(): string | null {
    if (!this.options.binaryPath || !this.options.fs.exists(this.options.paths.machineKeyPath)) return null;
    const ran = this.options.runner.runSync(this.options.binaryPath, ["id", "--machine-key", this.options.paths.machineKeyPath]);
    if (!ran.ok) return null;
    const line = ran.stdout.trim();
    return line.length > 0 ? line : null;
  }

  private async isOurHutOnPort(port: number): Promise<boolean> {
    const healthy = await this.options.prober.checkHealth(port);
    if (!healthy) return false;
    const localId = this.localMachineId();
    if (!localId) return true;
    const remoteId = await this.options.prober.probeMachineId(port);
    return remoteId === null || remoteId === localId;
  }

  async status(): Promise<HutStatusSnapshot> {
    const state = this.readState();
    const candidatePort = this.activePort ?? state.port ?? this.options.basePort ?? DEFAULT_RUNNER_PORT;
    const running = await this.options.prober.checkHealth(candidatePort);
    const keep: HutKeepLit = {
      whenClosed: Boolean(state.keep?.whenClosed),
      atLogin: Boolean(state.keep?.atLogin),
    };
    return {
      available: this.options.binaryPath !== null,
      running,
      url: running ? `http://127.0.0.1:${candidatePort}` : null,
      port: running ? candidatePort : (state.port ?? null),
      binaryPath: this.options.binaryPath,
      dataDir: this.options.paths.dataDir,
      logPath: this.options.paths.logPath,
      keep,
      error: this.lastError,
    };
  }

  async start(): Promise<HutStatusSnapshot> {
    return this.serialize(async () => {
      this.lastError = null;
      const binary = this.options.binaryPath;
      if (!binary) {
        this.lastError = "opensecond-server binary was not found beside the app or via OPENSECOND_SERVER_BIN.";
        return this.status();
      }

      const notYet = await this.moveLegacyHut();
      if (notYet) {
        this.lastError = notYet;
        return this.status();
      }

      this.options.fs.ensureDirPrivate(this.options.paths.dataDir);
      this.options.fs.ensureDirPrivate(this.options.paths.secretsDir);
      this.options.fs.ensureFilePrivate(this.options.paths.databasePath);

      const state = this.readState();
      const firstPort = state.port ?? this.options.basePort ?? DEFAULT_RUNNER_PORT;
      const ports: number[] = [firstPort];
      const base = this.options.basePort ?? DEFAULT_RUNNER_PORT;
      for (let p = base; p <= base + EXTRA_RUNNER_PORTS; p += 1) {
        if (!ports.includes(p)) ports.push(p);
      }

      // Reuse an already-running local hut if it matches our machine identity.
      for (const port of ports) {
        if (await this.isOurHutOnPort(port)) {
          this.activePort = port;
          this.writeState({ port });
          return this.status();
        }
      }

      // Find the first free port where nothing answers `/health`.
      let chosenPort: number | null = null;
      for (const port of ports) {
        const occupied = await this.options.prober.checkHealth(port);
        if (!occupied) {
          chosenPort = port;
          break;
        }
      }

      if (chosenPort === null) {
        this.lastError = `No free loopback port available between ${base} and ${base + EXTRA_RUNNER_PORTS}.`;
        return this.status();
      }

      const { pathEnv, agentCommand } = this.resolveSidecarRuntime();
      const args = [
        "serve",
        "--listen",
        `127.0.0.1:${chosenPort}`,
        "--database-url",
        databaseUrlFromPath(this.options.paths.databasePath),
        "--secrets-dir",
        this.options.paths.secretsDir,
        "--agent-command",
        agentCommand,
      ];

      const spawned = this.options.runner.spawnDetachedLog(
        binary,
        args,
        this.options.paths.dataDir,
        { PATH: pathEnv },
        this.options.paths.logPath,
      );
      this.child = spawned;
      this.activePort = chosenPort;
      this.writeState({ port: chosenPort, pid: spawned.pid });

      const deadline = Date.now() + (this.options.startTimeoutMs ?? 60_000);
      const pollMs = this.options.pollIntervalMs ?? 200;
      while (Date.now() < deadline) {
        if (await this.options.prober.checkHealth(chosenPort)) {
          if (this.restoreKeepLit) {
            // The data moved with its Keep Lit choice; the service it had was the old one, taken off before the move.
            this.restoreKeepLit = false;
            const keep = this.readState().keep;
            this.syncServiceManager({ whenClosed: Boolean(keep?.whenClosed), atLogin: Boolean(keep?.atLogin) });
          }
          return this.status();
        }
        if (spawned.hasExited()) {
          this.lastError = `Local hut exited before becoming ready. See ${this.options.paths.logPath}`;
          this.child = null;
          return this.status();
        }
        await new Promise((resolve) => setTimeout(resolve, pollMs));
      }

      this.lastError = `Local hut did not answer within 60 s. See ${this.options.paths.logPath}`;
      return this.status();
    });
  }

  async pairCode(): Promise<HutPairResult> {
    return this.serialize(() => {
      const binary = this.options.binaryPath;
      if (!binary) {
        throw new Error("opensecond-server binary is unavailable.");
      }
      const ran = this.options.runner.runSync(
        binary,
        ["pair", "--json", "--database-url", databaseUrlFromPath(this.options.paths.databasePath)],
        this.options.paths.dataDir,
      );
      if (!ran.ok) {
        throw new Error(ran.stderr.trim() || ran.stdout.trim() || "Failed to mint a local pairing code.");
      }
      const parsed = parsePairOutput(ran.stdout);
      if (!parsed) {
        throw new Error("opensecond-server pair did not return a pairing code.");
      }
      return Promise.resolve(parsed);
    });
  }

  async stop(): Promise<HutStatusSnapshot> {
    return this.serialize(async () => {
      const state = this.readState();
      const pid = this.child?.pid ?? state.pid;
      if (pid && pid > 0) {
        this.options.runner.terminatePid(pid);
        const deadline = Date.now() + (this.options.stopTimeoutMs ?? 15_000);
        const pollMs = this.options.pollIntervalMs ?? 200;
        while (Date.now() < deadline && this.options.runner.isPidAlive(pid)) {
          await new Promise((resolve) => setTimeout(resolve, pollMs));
        }
        if (this.options.runner.isPidAlive(pid)) {
          this.child?.kill("SIGKILL");
        }
      }
      this.child = null;
      this.activePort = null;
      this.writeState({ pid: undefined });
      return this.status();
    });
  }

  /** Returns up to `maxLines` lines from the tail of the local hut log file. */
  readLogs(maxLines = 200): string {
    const raw = this.options.fs.readText(this.options.paths.logPath);
    if (!raw) return "";
    const lines = raw.split(/\r?\n/);
    if (lines.length <= maxLines) return raw;
    return lines.slice(-maxLines).join("\n");
  }

  /** Updates Keep Lit preferences (`whenClosed` / `atLogin`) in `hut.json` and OS service managers. */
  async setKeepLit(keep: HutKeepLit): Promise<HutStatusSnapshot> {
    return this.serialize(async () => {
      const normalized: HutKeepLit = {
        whenClosed: Boolean(keep.whenClosed),
        atLogin: Boolean(keep.atLogin),
      };
      this.writeState({ keep: normalized });
      this.syncServiceManager(normalized);
      return this.status();
    });
  }

  private resolveSidecarRuntime(): { pathEnv: string; agentCommand: string } {
    const homeDir = this.options.paths.homeDir ?? path.dirname(this.options.paths.dataDir);
    const shellPath = this.options.resolveShellPath ? this.options.resolveShellPath() : resolveUserShellPath(this.options.platform);
    const pathEnv = buildSidecarPathEnv(this.options.platform, homeDir, process.env.PATH, shellPath);
    const configured = process.env.OPENSECOND_AGENT_COMMAND?.trim();
    const detected =
      this.options.resolveAgentCommand?.(pathEnv) ??
      detectLocalClaudeBinary({
        platform: this.options.platform,
        homeDir,
        searchPath: pathEnv,
        shellPath: null,
      }) ??
      "claude";
    const agentCommand = configured || detected;
    const finalPath = path.isAbsolute(agentCommand)
      ? buildClaudeSearchPath({
          platform: this.options.platform,
          homeDir,
          currentPath: pathEnv,
          shellPath: null,
          extraDirs: [path.dirname(agentCommand)],
        })
      : pathEnv;
    return { pathEnv: finalPath, agentCommand };
  }

  private syncServiceManager(keep: HutKeepLit): void {
    const disabled = this.options.serviceDisabled || process.env.OPENSECOND_HUT_SERVICE === "none";
    if (disabled) return;

    this.options.onLoginItemChange?.(keep.atLogin);

    const enabled = keep.whenClosed || keep.atLogin;
    const state = this.readState();
    const port = this.activePort ?? state.port ?? this.options.basePort ?? DEFAULT_RUNNER_PORT;
    const { pathEnv, agentCommand } = this.resolveSidecarRuntime();
    const serveArgs = [
      "serve",
      "--listen",
      `127.0.0.1:${port}`,
      "--database-url",
      databaseUrlFromPath(this.options.paths.databasePath),
      "--secrets-dir",
      this.options.paths.secretsDir,
      "--agent-command",
      agentCommand,
    ];

    if (this.options.platform === "darwin" && this.options.paths.launchAgentPath) {
      const plistPath = this.options.paths.launchAgentPath;
      const uid = typeof process.getuid === "function" ? process.getuid() : 501;
      const domain = `gui/${uid}`;
      const target = `${domain}/ai.opensecond.hut`;
      this.options.runner.runSync("/bin/launchctl", ["bootout", target]);

      if (enabled && this.options.binaryPath) {
        this.options.fs.ensureDirPrivate(path.dirname(plistPath));
        this.options.fs.writeTextPrivate(
          plistPath,
          buildLaunchAgentPlist({
            binary: this.options.binaryPath,
            args: serveArgs,
            dataDir: this.options.paths.dataDir,
            logPath: this.options.paths.logPath,
            pathEnv,
            atLogin: keep.atLogin,
          }),
        );
        this.options.runner.runSync("/usr/bin/xattr", ["-d", "com.apple.quarantine", plistPath]);
        this.options.runner.runSync("/bin/launchctl", ["bootstrap", domain, plistPath]);
      } else {
        this.options.fs.removeFile?.(plistPath);
      }
      return;
    }

    if (this.options.platform === "linux" && this.options.paths.systemdUnitPath) {
      const unitPath = this.options.paths.systemdUnitPath;
      if (enabled && this.options.binaryPath) {
        this.options.fs.ensureDirPrivate(path.dirname(unitPath));
        this.options.fs.writeTextPrivate(
          unitPath,
          buildSystemdUnit({
            binary: this.options.binaryPath,
            args: serveArgs,
            dataDir: this.options.paths.dataDir,
            logPath: this.options.paths.logPath,
            pathEnv,
          }),
        );
        this.options.runner.runSync("systemctl", ["--user", "daemon-reload"]);
        this.options.runner.runSync("systemctl", ["--user", keep.atLogin ? "enable" : "disable", "opensecond-hut.service"]);
      } else {
        this.options.runner.runSync("systemctl", ["--user", "disable", "opensecond-hut.service"]);
        this.options.fs.removeFile?.(unitPath);
        this.options.runner.runSync("systemctl", ["--user", "daemon-reload"]);
      }
    }
  }

  /** Sends non-blocking SIGTERM to an app-owned sidecar on quit per ADR 0030 and ADR 0036. */
  letGoOnQuit(): void {
    const state = this.readState();
    const keepLit = Boolean(state.keep?.whenClosed || state.keep?.atLogin);
    if (keepLit) return;
    const pid = this.child?.pid ?? state.pid;
    if (pid && pid > 0) {
      this.options.runner.terminatePid(pid);
    }
    this.child = null;
  }
}
