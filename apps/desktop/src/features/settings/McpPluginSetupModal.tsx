import { useEffect, useMemo, useState } from "react";
import type { SwitchPage } from "@/api/types.ts";
import { Badge, Button, Dialog, Icon, Input, SegmentedControl, Switch, useToast } from "@/design-system/index.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { resolveMcpPluginLiveState, type CustomMcpConfigInput, type McpPluginCatalogEntry } from "./pluginsCatalog.ts";

export interface McpPluginSetupModalProps {
  entry: McpPluginCatalogEntry | null;
  onClose: () => void;
  switches: SwitchPage;
  onToggleMcp: (name: string, on: boolean) => Promise<void>;
  onReconnectMcp: (name: string) => Promise<void>;
}

/** Guided setup modal for curated MCP plugins with live switch state, env checklist, mcpServers JSON, and Room 1 prompt. */
export function McpPluginSetupModal({ entry, onClose, switches, onToggleMcp, onReconnectMcp }: McpPluginSetupModalProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();

  const [serverKey, setServerKey] = useState("custom-server");
  const [transport, setTransport] = useState<"stdio" | "http">("stdio");
  const [command, setCommand] = useState("npx");
  const [args, setArgs] = useState("-y @example/mcp-server");
  const [url, setUrl] = useState("https://mcp.example.com/mcp");
  const [envVarName, setEnvVarName] = useState("");
  const [directoryPath, setDirectoryPath] = useState("/path/to/workspace");
  const [sendingPrompt, setSendingPrompt] = useState(false);
  const [promptSent, setPromptSent] = useState<string | null>(null);
  const [switchBusy, setSwitchBusy] = useState(false);

  useEffect(() => {
    if (!entry) return;
    setServerKey(entry.defaultServerKey);
    setTransport(entry.transport);
    setCommand("npx");
    setArgs("-y @example/mcp-server");
    setUrl(
      entry.id === "bunyan-memory"
        ? "http://127.0.0.1:8080/mcp"
        : entry.id === "linear"
          ? "https://mcp.linear.app/mcp"
          : "https://mcp.example.com/mcp",
    );
    setEnvVarName("");
    setDirectoryPath("/path/to/workspace");
    setPromptSent(null);
    setSendingPrompt(false);
    setSwitchBusy(false);
  }, [entry]);

  const configOpts = useMemo<CustomMcpConfigInput>(() => {
    if (!entry) return {};
    if (entry.id === "custom-mcp") {
      return {
        serverKey,
        transport,
        command,
        args,
        url,
        envVarName: envVarName.trim() || undefined,
      };
    }
    if (entry.id === "filesystem") {
      return { directoryPath };
    }
    if (entry.id === "bunyan-memory") {
      return { url };
    }
    return {};
  }, [args, command, directoryPath, entry, envVarName, serverKey, transport, url]);

  const snippetJson = useMemo(() => {
    if (!entry) return "";
    return JSON.stringify(entry.buildConfigSnippet(configOpts), null, 2);
  }, [configOpts, entry]);

  const setupPrompt = useMemo(() => {
    if (!entry) return "";
    return entry.buildSetupPrompt(configOpts);
  }, [configOpts, entry]);

  const liveState = useMemo(() => (entry ? resolveMcpPluginLiveState(entry, switches) : null), [entry, switches]);

  const copyValue = (text: string, label: string) => {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      navigator.clipboard.writeText(text).catch(() => undefined);
    }
    pushToast({ title: `Copied ${label}`, tone: "info" });
  };

  const handleSendPrompt = async () => {
    if (!entry) return;
    setSendingPrompt(true);
    try {
      await store.getState().sendPrompt(1, setupPrompt);
      const msg = `Sent ${entry.name} MCP configuration request to Main chat.`;
      setPromptSent(msg);
      pushToast({ title: "Setup prompt sent to Main chat", description: entry.name, tone: "success" });
    } catch (err) {
      pushToast({
        title: "Could not send MCP setup prompt",
        description: err instanceof Error ? err.message : "Error",
        tone: "danger",
      });
    } finally {
      setSendingPrompt(false);
    }
  };

  const handleToggle = async (on: boolean) => {
    if (!liveState?.server) return;
    setSwitchBusy(true);
    try {
      await onToggleMcp(liveState.server.name, on);
    } catch (err) {
      pushToast({
        title: "Could not update MCP switch",
        description: err instanceof Error ? err.message : "Error",
        tone: "danger",
      });
    } finally {
      setSwitchBusy(false);
    }
  };

  const handleReconnect = async () => {
    if (!liveState?.server) return;
    setSwitchBusy(true);
    try {
      await onReconnectMcp(liveState.server.name);
    } catch (err) {
      pushToast({
        title: "Reconnect failed",
        description: err instanceof Error ? err.message : "Error",
        tone: "danger",
      });
    } finally {
      setSwitchBusy(false);
    }
  };

  const cleanCustomEnv = envVarName
    .trim()
    .toUpperCase()
    .replace(/[^A-Z0-9_]+/g, "_");

  return (
    <Dialog
      open={entry !== null}
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      size="lg"
      title={entry ? `${entry.name} · MCP Plugin Setup` : "MCP Plugin Setup"}
      description={entry?.unlocks}
      footer={
        <Button size="sm" variant="secondary" onClick={onClose}>
          Close
        </Button>
      }
    >
      {entry && liveState && (
        <div data-testid="mcp-plugin-setup-modal" className="flex flex-col gap-4">
          {/* Classification & Live Switch Status */}
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3">
            <div className="flex flex-wrap items-center gap-2">
              <Badge tone="info">Installable MCP Plugin</Badge>
              <Badge tone="neutral">{entry.id === "custom-mcp" ? transport.toUpperCase() : entry.transport.toUpperCase()}</Badge>
              <Badge tone={liveState.badgeTone} dot>
                {liveState.statusLabel}
              </Badge>
              {liveState.server && (
                <span className="font-mono text-caption text-[var(--eh-text-muted)]">server: {liveState.server.name}</span>
              )}
            </div>
            {liveState.server && (
              <div className="flex items-center gap-2">
                {(liveState.server.state === "failed" || liveState.server.state === "needs-auth") && (
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={switchBusy}
                    iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
                    onClick={() => {
                      handleReconnect().catch(() => undefined);
                    }}
                  >
                    Reconnect
                  </Button>
                )}
                <Switch
                  checked={liveState.server.on}
                  disabled={liveState.server.fixed || switchBusy}
                  onCheckedChange={(checked) => {
                    handleToggle(checked).catch(() => undefined);
                  }}
                  aria-label={`Enable ${entry.name} MCP server`}
                />
              </div>
            )}
          </div>

          {/* Interactive Customization Inputs */}
          {entry.id === "filesystem" && (
            <Input
              label="Workspace directory path"
              inputSize="sm"
              monospace
              value={directoryPath}
              onChange={(e) => setDirectoryPath(e.target.value)}
              placeholder="/path/to/workspace"
              hint="Folder exposed to the Filesystem MCP server on Central Hut or Runner."
            />
          )}

          {entry.id === "bunyan-memory" && (
            <Input
              label="Bunyan Memory MCP endpoint URL"
              inputSize="sm"
              monospace
              value={url}
              onChange={(e) => setUrl(e.target.value)}
              placeholder="http://127.0.0.1:8080/mcp"
            />
          )}

          {entry.id === "custom-mcp" && (
            <div className="flex flex-col gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="text-caption font-semibold text-[var(--eh-text)]">Custom MCP configuration</span>
                <SegmentedControl
                  size="sm"
                  aria-label="Custom MCP transport"
                  value={transport}
                  onChange={setTransport}
                  options={[
                    { value: "stdio", label: "stdio command" },
                    { value: "http", label: "HTTP endpoint" },
                  ]}
                />
              </div>
              <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                <Input
                  label="Server key"
                  inputSize="sm"
                  monospace
                  value={serverKey}
                  onChange={(e) => setServerKey(e.target.value)}
                  placeholder="my-mcp"
                />
                <Input
                  label="Optional secret env var name"
                  inputSize="sm"
                  monospace
                  value={envVarName}
                  onChange={(e) => setEnvVarName(e.target.value)}
                  placeholder="MY_MCP_TOKEN"
                />
              </div>
              {transport === "stdio" ? (
                <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                  <Input
                    label="Command"
                    inputSize="sm"
                    monospace
                    value={command}
                    onChange={(e) => setCommand(e.target.value)}
                    placeholder="npx"
                  />
                  <Input
                    label="Arguments"
                    inputSize="sm"
                    monospace
                    value={args}
                    onChange={(e) => setArgs(e.target.value)}
                    placeholder="-y @example/mcp-server"
                  />
                </div>
              ) : (
                <Input
                  label="Streamable HTTP MCP URL"
                  inputSize="sm"
                  monospace
                  value={url}
                  onChange={(e) => setUrl(e.target.value)}
                  placeholder="https://mcp.example.com/mcp"
                />
              )}
            </div>
          )}

          {/* Required Environment / Secrets Checklist */}
          <div className="flex flex-col gap-2">
            <div className="text-caption font-semibold text-[var(--eh-text)]">Required environment &amp; secrets checklist</div>
            {entry.id === "custom-mcp" ? (
              <div className="rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-2 text-caption text-[var(--eh-text-muted)]">
                {cleanCustomEnv ? (
                  <span>
                    Save <code className="font-mono text-[var(--eh-text)]">{cleanCustomEnv}</code> privately on your Central Hut (via a
                    one-time secret page — never paste raw tokens into chat).
                  </span>
                ) : (
                  <span>
                    No secret env var specified yet. Add an optional env var above if this server needs an API key or bearer token.
                  </span>
                )}
              </div>
            ) : entry.envChecklist.length === 0 ? (
              <div className="rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-2 text-caption text-[var(--eh-text-muted)]">
                No API keys or secret tokens required — configure the allowed path below and add it to Central Hut.
              </div>
            ) : (
              <div className="flex flex-col gap-1.5">
                {entry.envChecklist.map((req) => (
                  <div
                    key={req.name}
                    className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-2"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2">
                        <code className="font-mono text-caption font-semibold text-[var(--eh-text)]">{req.name}</code>
                        <Badge tone={req.optional ? "neutral" : "warn"}>{req.optional ? "Optional" : "Required"}</Badge>
                      </div>
                      <div className="text-caption text-[var(--eh-text-muted)]">{req.label}</div>
                    </div>
                    <code className="font-mono text-micro text-[var(--eh-text-faint)]">{req.placeholder}</code>
                  </div>
                ))}
                <p className="text-caption text-[var(--eh-text-muted)]">
                  Keep tokens in Central Hut secrets or runner environment variables — never paste raw credentials into chat.
                </p>
              </div>
            )}
          </div>

          {/* Central Hut mcpServers JSON Snippet */}
          <div className="flex flex-col gap-1.5">
            <div className="flex items-center justify-between gap-2">
              <span className="text-caption font-semibold text-[var(--eh-text)]">Central Hut mcpServers JSON</span>
              <Button
                size="sm"
                variant="ghost"
                data-testid="mcp-copy-json"
                iconLeft={<Icon name="copy" className="h-3.5 w-3.5" />}
                onClick={() => copyValue(snippetJson, `${entry.name} MCP JSON`)}
              >
                Copy JSON
              </Button>
            </div>
            <pre className="max-h-[180px] overflow-auto rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] p-3 font-mono text-caption text-[var(--eh-text)] select-all">
              <code>{snippetJson}</code>
            </pre>
          </div>

          {/* Guided Room 1 Setup */}
          <div className="flex flex-wrap items-center gap-2">
            <Button
              size="sm"
              variant="primary"
              data-testid="mcp-send-setup-prompt"
              loading={sendingPrompt}
              iconLeft={<Icon name="sparkles" className="h-3.5 w-3.5" />}
              onClick={() => {
                handleSendPrompt().catch(() => undefined);
              }}
            >
              Set up with Assistant in Main chat
            </Button>
            <Button
              size="sm"
              variant="ghost"
              iconLeft={<Icon name="copy" className="h-3.5 w-3.5" />}
              onClick={() => copyValue(setupPrompt, "setup prompt")}
            >
              Copy setup prompt
            </Button>
          </div>

          {promptSent && (
            <div
              data-testid="mcp-prompt-sent"
              className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-sm)] bg-[var(--eh-success-soft)] px-3 py-2 text-caption text-[var(--eh-success-text)]"
            >
              <span>{promptSent}</span>
              <Button
                size="sm"
                variant="secondary"
                onClick={() => {
                  onClose();
                  store.getState().navigate({ kind: "room", roomId: 1 });
                }}
              >
                Open Main chat
              </Button>
            </div>
          )}
        </div>
      )}
    </Dialog>
  );
}
