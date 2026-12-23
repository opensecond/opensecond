import { useCallback, useEffect, useRef, useState } from "react";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { ClaudeCliStatus } from "@/api/types.ts";
import { Badge, Button, Icon, Input, cn, useToast } from "@/design-system/index.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";

const FOCUS_RECHECK_DEBOUNCE_MS = 1_500;
const INSTALL_COMMAND_UNIX = "curl -fsSL https://claude.ai/install.sh | bash";
const INSTALL_COMMAND_WIN = "irm https://claude.ai/install.ps1 | iex";
export const CLAUDE_INSTALL_DOCS_URL = "https://docs.anthropic.com/en/docs/claude-code/getting-started";

export interface ClaudeSubscriptionCardProps {
  client: OpenSecondApiClient | null;
  endpointUrl?: string | null;
  isPreview?: boolean;
  binaryPath: string;
  configDir: string;
  onBinaryPathChange: (value: string) => void;
  onConfigDirChange: (value: string) => void;
  onStatusChange?: (status: ClaudeCliStatus | null) => void;
  primaryActionLabel?: string;
  primaryActionLoading?: boolean;
  onPrimaryAction?: (status: ClaudeCliStatus | null) => void;
  onSwitchToApiKey?: () => void;
  compact?: boolean;
}

export function isLoopbackEndpoint(url?: string | null): boolean {
  const trimmed = url?.trim();
  if (!trimmed) return true;
  try {
    const parsed = new URL(trimmed);
    const host = parsed.hostname.toLowerCase();
    return host === "127.0.0.1" || host === "localhost" || host === "::1" || host === "[::1]";
  } catch {
    return false;
  }
}

function defaultInstallCommandForUi(): string {
  if (typeof navigator !== "undefined") {
    const sig = `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}`.toLowerCase();
    if (sig.includes("win")) {
      return INSTALL_COMMAND_WIN;
    }
  }
  return INSTALL_COMMAND_UNIX;
}

function buildDisplayLoginCommand(binaryPath: string, configDir: string, detectedBinary?: string): string {
  const bin = binaryPath.trim() || detectedBinary || "claude";
  const cfg = configDir.trim();
  const isWin =
    typeof navigator !== "undefined" && `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}`.toLowerCase().includes("win");
  const quotedBin = bin === "claude" ? "claude" : bin.includes(" ") ? `"${bin}"` : bin;
  if (isWin) {
    const prefix = cfg ? `$env:CLAUDE_CONFIG_DIR="${cfg}"; ` : "";
    return `${prefix}${quotedBin} auth login`;
  }
  const prefix = cfg ? `CLAUDE_CONFIG_DIR="${cfg}" ` : "";
  return `${prefix}${quotedBin} auth login`;
}

/** Live Claude Code CLI detection, sign-in/install launcher, and status card. */
export function ClaudeSubscriptionCard({
  client,
  endpointUrl,
  isPreview = false,
  binaryPath,
  configDir,
  onBinaryPathChange,
  onConfigDirChange,
  onStatusChange,
  primaryActionLabel = "Continue with Claude Subscription",
  primaryActionLoading = false,
  onPrimaryAction,
  onSwitchToApiKey,
  compact = false,
}: ClaudeSubscriptionCardProps) {
  const { pushToast } = useToast();
  const [status, setStatus] = useState<ClaudeCliStatus | null>(null);
  const [checking, setChecking] = useState(false);
  const [launchingSignIn, setLaunchingSignIn] = useState(false);
  const [launchingInstall, setLaunchingInstall] = useState(false);
  const [launchingServerSetup, setLaunchingServerSetup] = useState(false);
  const [copiedCommand, setCopiedCommand] = useState<string | null>(null);
  const [showAdvanced, setShowAdvanced] = useState(() => Boolean(binaryPath.trim() || configDir.trim()));

  const bridge = getDesktopBridge();
  const isLocalHost = isLoopbackEndpoint(endpointUrl);
  const hasDesktopHelpers = isLocalHost && Boolean(bridge.claude);

  const probeSeqRef = useRef(0);
  const probingRef = useRef(false);
  const abortRef = useRef<AbortController | null>(null);
  const lastFocusProbeAtRef = useRef(0);
  const pathsRef = useRef({ binaryPath, configDir });

  useEffect(() => {
    pathsRef.current = { binaryPath, configDir };
  }, [binaryPath, configDir]);

  const publishStatus = useCallback(
    (next: ClaudeCliStatus | null) => {
      setStatus(next);
      onStatusChange?.(next);
    },
    [onStatusChange],
  );

  const runProbe = useCallback(
    async (explicitBinary?: string, explicitConfig?: string) => {
      const targetBinary = (explicitBinary ?? pathsRef.current.binaryPath).trim() || undefined;
      const targetConfig = (explicitConfig ?? pathsRef.current.configDir).trim() || undefined;
      const seq = probeSeqRef.current + 1;
      probeSeqRef.current = seq;
      abortRef.current?.abort();

      if (isPreview) {
        const previewStatus: ClaudeCliStatus = {
          state: "ready",
          binaryPath: targetBinary ?? "/usr/local/bin/claude",
          version: "2.1.0",
          loggedIn: true,
          authMethod: "claude.ai",
          subscription: "Claude Max",
          email: "demo@example.com",
          configDir: targetConfig,
        };
        publishStatus(previewStatus);
        return;
      }

      const ctrl = new AbortController();
      abortRef.current = ctrl;
      probingRef.current = true;
      setChecking(true);

      try {
        let next: ClaudeCliStatus;
        if (client) {
          next = await client.getClaudeCliStatus(
            {
              ...(targetBinary ? { binaryPath: targetBinary } : {}),
              ...(targetConfig ? { configDir: targetConfig } : {}),
            },
            ctrl.signal,
          );
        } else if (isLocalHost && bridge.claude) {
          next = await bridge.claude.getStatus({
            ...(targetBinary ? { binaryPath: targetBinary } : {}),
            ...(targetConfig ? { configDir: targetConfig } : {}),
          });
        } else {
          next = {
            state: "not_installed",
            loggedIn: false,
            detail: "Connect to your OpenSecond server first to check Claude Code on that computer.",
          };
        }

        if (probeSeqRef.current === seq) {
          publishStatus(next);
        }
      } catch (err) {
        if (ctrl.signal.aborted || probeSeqRef.current !== seq) return;
        publishStatus({
          state: "error",
          loggedIn: false,
          detail: err instanceof Error ? err.message : "Could not inspect Claude Code CLI status.",
        });
      } finally {
        if (probeSeqRef.current === seq) {
          probingRef.current = false;
          setChecking(false);
        }
      }
    },
    [bridge.claude, client, isLocalHost, isPreview, publishStatus],
  );

  useEffect(() => {
    runProbe().catch(() => undefined);
    return () => {
      probeSeqRef.current += 1;
      abortRef.current?.abort();
    };
  }, [runProbe]);

  useEffect(() => {
    const maybeRefreshOnReturn = () => {
      if (document.visibilityState && document.visibilityState !== "visible") return;
      if (probingRef.current) return;
      const now = Date.now();
      if (now - lastFocusProbeAtRef.current < FOCUS_RECHECK_DEBOUNCE_MS) return;
      lastFocusProbeAtRef.current = now;
      runProbe().catch(() => undefined);
    };
    window.addEventListener("focus", maybeRefreshOnReturn);
    document.addEventListener("visibilitychange", maybeRefreshOnReturn);
    return () => {
      window.removeEventListener("focus", maybeRefreshOnReturn);
      document.removeEventListener("visibilitychange", maybeRefreshOnReturn);
    };
  }, [runProbe]);

  const copyCommand = async (command: string, label: string) => {
    try {
      if (!navigator.clipboard?.writeText) {
        throw new Error("Clipboard unavailable");
      }
      await navigator.clipboard.writeText(command);
      setCopiedCommand(command);
      window.setTimeout(() => {
        setCopiedCommand((prev) => (prev === command ? null : prev));
      }, 2_000);
      pushToast({ title: `Copied ${label}`, tone: "success" });
    } catch {
      pushToast({ title: `Copy failed — select and copy: ${command}`, tone: "warn" });
    }
  };

  const handleInstall = async () => {
    const claudeBridge = bridge.claude;
    if (!claudeBridge) return;
    setLaunchingInstall(true);
    try {
      const result = await claudeBridge.install();
      pushToast({
        title: result.launched ? "Installer opened in terminal" : "Run the install command in terminal",
        description: result.detail,
        tone: result.launched ? "info" : "warn",
      });
    } catch (err) {
      pushToast({
        title: "Could not open installer",
        description: err instanceof Error ? err.message : "Copy and run the install command manually.",
        tone: "danger",
      });
    } finally {
      setLaunchingInstall(false);
    }
  };

  const handleSignIn = async () => {
    const claudeBridge = bridge.claude;
    if (!claudeBridge) return;
    setLaunchingSignIn(true);
    try {
      const result = await claudeBridge.signIn({
        ...(binaryPath.trim() ? { binaryPath: binaryPath.trim() } : {}),
        ...(configDir.trim() ? { configDir: configDir.trim() } : {}),
      });
      pushToast({
        title: result.launched ? "Sign-in opened in terminal" : "Sign in via terminal",
        description: result.detail,
        tone: result.launched ? "info" : "warn",
      });
    } catch (err) {
      pushToast({
        title: "Could not start sign-in",
        description: err instanceof Error ? err.message : "Run `claude auth login` in terminal.",
        tone: "danger",
      });
    } finally {
      setLaunchingSignIn(false);
    }
  };

  const handleServerSetup = async () => {
    if (!client || isPreview) return;
    setLaunchingServerSetup(true);
    try {
      const page = await client.listRunners();
      const target = page.runners?.find((r) => r.connected) ?? page.runners?.[0];
      if (!target) {
        pushToast({ title: "No runner computer is connected yet", tone: "warn" });
        return;
      }
      const job = await client.startEngineSetup(target.name, { engine: "claude" });
      if (job.state === "sign_in" && job.signInUrl) {
        bridge.shell.openExternal(job.signInUrl).catch(() => undefined);
      }
      pushToast({
        title: job.state === "ready" ? "Claude Code is ready" : "Claude setup started on server",
        description: job.message ?? "Re-check once setup completes.",
        tone: job.state === "failed" ? "danger" : "info",
      });
      await runProbe();
    } catch (err) {
      pushToast({
        title: "Could not start automatic setup",
        description: err instanceof Error ? err.message : "Run the command manually and click Re-check.",
        tone: "danger",
      });
    } finally {
      setLaunchingServerSetup(false);
    }
  };

  const installCommand = defaultInstallCommandForUi();
  const loginCommand = buildDisplayLoginCommand(binaryPath, configDir, status?.binaryPath ?? undefined);

  const renderCommandBox = (command: string, label: string, testIds?: { code?: string; copy?: string }) => (
    <div className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-2.5 py-1.5">
      <code
        data-testid={testIds?.code}
        className="min-w-0 flex-1 overflow-x-auto font-mono text-[11.5px] text-[var(--eh-text)] select-all whitespace-nowrap"
      >
        {command}
      </code>
      <Button
        size="sm"
        variant="ghost"
        data-testid={testIds?.copy}
        onClick={() => {
          copyCommand(command, label).catch(() => undefined);
        }}
        iconLeft={<Icon name={copiedCommand === command ? "check" : "copy"} className="h-3.5 w-3.5" />}
      >
        {copiedCommand === command ? "Copied" : "Copy"}
      </Button>
    </div>
  );

  const stateBadge = () => {
    if (checking && !status) {
      return (
        <Badge tone="info" dot>
          Checking Claude CLI…
        </Badge>
      );
    }
    switch (status?.state) {
      case "ready":
        return (
          <Badge tone="success" dot>
            {status.subscription ? `Connected · ${status.subscription}` : "Connected"}
          </Badge>
        );
      case "installed_not_logged_in":
        return (
          <Badge tone="warn" dot>
            Sign-in required
          </Badge>
        );
      case "not_installed":
        return (
          <Badge tone="warn" dot>
            Claude Code not found
          </Badge>
        );
      case "error":
        return (
          <Badge tone="danger" dot>
            Check failed
          </Badge>
        );
      default:
        return <Badge tone="neutral">Idle</Badge>;
    }
  };

  return (
    <div
      className={cn(
        "flex flex-col gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)]",
        compact ? "p-3.5" : "p-4",
      )}
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Icon name="sparkles" className="h-4 w-4 text-[var(--eh-text)]" />
          <span className="text-[13.5px] font-semibold text-[var(--eh-text)]">Claude Code CLI Status</span>
          {stateBadge()}
        </div>
        <Button
          size="sm"
          variant="ghost"
          loading={checking}
          data-testid="claude-recheck-btn"
          iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
          onClick={() => {
            runProbe().catch(() => undefined);
          }}
        >
          Re-check
        </Button>
      </div>

      {checking && !status && (
        <div className="flex items-center gap-2 py-2 text-[12.5px] text-[var(--eh-text-muted)]">
          <Icon name="loader" className="h-4 w-4 animate-spin text-[var(--eh-text)]" />
          <span>Detecting Claude Code binary and authentication status…</span>
        </div>
      )}

      {status?.state === "ready" && (
        <div className="flex flex-col gap-2.5" data-testid="claude-status-ready">
          <div className="flex flex-col gap-1 text-[12.5px] text-[var(--eh-text-muted)]">
            <div className="flex items-center gap-2 font-medium text-[var(--eh-text)]">
              <Icon name="check-circle" className="h-4 w-4 text-[var(--eh-success)]" />
              <span>
                {status.email
                  ? `Signed in as ${status.email}${status.subscription ? ` (${status.subscription})` : ""}`
                  : status.subscription
                    ? `Ready with ${status.subscription}`
                    : "Claude Code CLI is installed and signed in"}
              </span>
            </div>
            {(status.binaryPath || status.version || status.orgName) && (
              <div className="flex flex-wrap items-center gap-x-3 gap-y-1 pl-6 text-[11.5px] text-[var(--eh-text-faint)]">
                {status.version && <span>Version {status.version}</span>}
                {status.orgName && <span>Org: {status.orgName}</span>}
                {status.binaryPath && <span className="font-mono">{status.binaryPath}</span>}
              </div>
            )}
          </div>
          {onPrimaryAction && (
            <div className="flex flex-wrap items-center justify-end gap-2 pt-1">
              <Button
                variant="primary"
                size={compact ? "sm" : "md"}
                loading={primaryActionLoading}
                iconRight={<Icon name="arrow-right" className="h-4 w-4" />}
                onClick={() => onPrimaryAction(status)}
              >
                {primaryActionLabel}
              </Button>
            </div>
          )}
        </div>
      )}

      {status?.state === "installed_not_logged_in" && (
        <div className="flex flex-col gap-2.5" data-testid="claude-status-not-logged-in">
          <div className="flex flex-col gap-1 text-[12.5px] text-[var(--eh-text-muted)]">
            <div className="flex items-center gap-2 font-medium text-[var(--eh-text)]">
              <Icon name="alert-triangle" className="h-4 w-4 text-[var(--eh-warn)]" />
              <span>Claude Code CLI is installed, but you are not signed in yet.</span>
            </div>
            {(status.binaryPath || status.version) && (
              <div className="flex flex-wrap items-center gap-x-3 gap-y-1 pl-6 text-[11.5px] text-[var(--eh-text-faint)]">
                {status.version && <span>Version {status.version}</span>}
                {status.binaryPath && <span className="font-mono">{status.binaryPath}</span>}
              </div>
            )}
            {!isLocalHost && (
              <p className="pl-6 text-[11.5px] text-[var(--eh-text-faint)]">
                Run this command on the computer running your OpenSecond server, complete OAuth login, then click Re-check.
              </p>
            )}
          </div>
          {renderCommandBox(loginCommand, "sign-in command")}
          <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
            {onSwitchToApiKey ? (
              <Button size="sm" variant="ghost" onClick={onSwitchToApiKey}>
                Use an API key instead
              </Button>
            ) : (
              <span />
            )}
            <div className="flex items-center gap-2">
              {hasDesktopHelpers && (
                <Button
                  size="sm"
                  variant="primary"
                  loading={launchingSignIn}
                  iconLeft={<Icon name="terminal" className="h-3.5 w-3.5" />}
                  onClick={() => {
                    handleSignIn().catch(() => undefined);
                  }}
                >
                  Sign in with Claude
                </Button>
              )}
              {!hasDesktopHelpers && client && !isPreview && (
                <Button
                  size="sm"
                  variant="primary"
                  data-testid="claude-server-setup-btn"
                  loading={launchingServerSetup}
                  onClick={() => {
                    handleServerSetup().catch(() => undefined);
                  }}
                >
                  Set up automatically on server
                </Button>
              )}
              <Button
                size="sm"
                variant="secondary"
                loading={checking}
                onClick={() => {
                  runProbe().catch(() => undefined);
                }}
              >
                Re-check
              </Button>
            </div>
          </div>
        </div>
      )}

      {status?.state === "not_installed" && (
        <div className="flex flex-col gap-2.5" data-testid="claude-status-not-installed">
          <div className="flex flex-col gap-1 text-[12.5px] text-[var(--eh-text-muted)]">
            <div className="flex items-center gap-2 font-medium text-[var(--eh-text)]">
              <Icon name="alert-triangle" className="h-4 w-4 text-[var(--eh-warn)]" />
              <span>Claude Code CLI is required to use your Claude Pro or Max subscription.</span>
            </div>
            <p className="pl-6 text-[12px] text-[var(--eh-text-muted)]">
              {isLocalHost
                ? "Install Claude Code, sign in with your Claude account, and OpenSecond will detect it automatically."
                : "Install and sign in to Claude Code on the computer running your OpenSecond server, then click Re-check."}
            </p>
          </div>
          {renderCommandBox(installCommand, "install command", {
            code: "claude-install-command",
            copy: "claude-copy-install-btn",
          })}
          <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
            <div className="flex flex-wrap items-center gap-3">
              <a
                href={CLAUDE_INSTALL_DOCS_URL}
                target="_blank"
                rel="noopener noreferrer"
                data-testid="claude-official-install-link"
                onClick={(e) => {
                  e.preventDefault();
                  bridge.shell.openExternal(CLAUDE_INSTALL_DOCS_URL).catch(() => undefined);
                }}
                className="inline-flex items-center gap-1.5 text-[12px] font-medium text-[var(--eh-text)] hover:underline"
              >
                <Icon name="external-link" className="h-3.5 w-3.5" />
                <span>Official install guide</span>
              </a>
              {onSwitchToApiKey && (
                <Button size="sm" variant="ghost" onClick={onSwitchToApiKey}>
                  Use an API key instead
                </Button>
              )}
            </div>
            <div className="flex items-center gap-2">
              {hasDesktopHelpers && (
                <Button
                  size="sm"
                  variant="primary"
                  loading={launchingInstall}
                  iconLeft={<Icon name="terminal" className="h-3.5 w-3.5" />}
                  onClick={() => {
                    handleInstall().catch(() => undefined);
                  }}
                >
                  Install Claude Code
                </Button>
              )}
              {!hasDesktopHelpers && client && !isPreview && (
                <Button
                  size="sm"
                  variant="primary"
                  data-testid="claude-server-setup-btn"
                  loading={launchingServerSetup}
                  onClick={() => {
                    handleServerSetup().catch(() => undefined);
                  }}
                >
                  Set up automatically on server
                </Button>
              )}
              <Button
                size="sm"
                variant="secondary"
                loading={checking}
                onClick={() => {
                  runProbe().catch(() => undefined);
                }}
              >
                Re-check
              </Button>
            </div>
          </div>
        </div>
      )}

      {status?.state === "error" && (
        <div className="flex flex-col gap-2.5" data-testid="claude-status-error">
          <div className="flex flex-col gap-1 text-[12.5px] text-[var(--eh-danger)]">
            <div className="flex items-center gap-2 font-medium">
              <Icon name="alert-circle" className="h-4 w-4 shrink-0" />
              <span>{status.detail || "Could not verify Claude Code authentication status."}</span>
            </div>
            {status.binaryPath && <div className="pl-6 font-mono text-[11.5px] text-[var(--eh-text-faint)]">{status.binaryPath}</div>}
          </div>
          <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
            {onSwitchToApiKey ? (
              <Button size="sm" variant="ghost" onClick={onSwitchToApiKey}>
                Use an API key instead
              </Button>
            ) : (
              <span />
            )}
            <div className="flex items-center gap-2">
              {hasDesktopHelpers && status.binaryPath && (
                <Button
                  size="sm"
                  variant="secondary"
                  loading={launchingSignIn}
                  iconLeft={<Icon name="terminal" className="h-3.5 w-3.5" />}
                  onClick={() => {
                    handleSignIn().catch(() => undefined);
                  }}
                >
                  Sign in with Claude
                </Button>
              )}
              <Button
                size="sm"
                variant="primary"
                loading={checking}
                onClick={() => {
                  runProbe().catch(() => undefined);
                }}
              >
                Re-check
              </Button>
            </div>
          </div>
        </div>
      )}

      <div className="border-t border-[var(--eh-border-subtle)] pt-2">
        <button
          type="button"
          data-testid="claude-advanced-toggle"
          onClick={() => setShowAdvanced((open) => !open)}
          className="flex items-center gap-1.5 text-[12px] font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
        >
          <Icon name={showAdvanced ? "chevron-down" : "chevron-right"} className="h-3.5 w-3.5" />
          <span>Advanced CLI &amp; multi-account options</span>
        </button>

        {showAdvanced && (
          <div className="mt-2.5 flex flex-col gap-2.5">
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
              <Input
                label="Custom claude binary path"
                monospace
                inputSize="sm"
                value={binaryPath}
                onChange={(e) => onBinaryPathChange(e.target.value)}
                placeholder="Auto-detect from PATH"
              />
              <Input
                label="CLAUDE_CONFIG_DIR"
                monospace
                inputSize="sm"
                value={configDir}
                onChange={(e) => onConfigDirChange(e.target.value)}
                placeholder="~/.claude (optional multi-account profile)"
              />
            </div>
            <div className="flex justify-end">
              <Button
                size="sm"
                variant="secondary"
                loading={checking}
                onClick={() => {
                  runProbe(binaryPath, configDir).catch(() => undefined);
                }}
              >
                Apply &amp; re-check
              </Button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
