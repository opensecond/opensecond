import { useCallback, useEffect, useState } from "react";
import type {
  InboundClientCreated,
  InboundClientView,
  InboundMemoryConfig,
  InboundMemoryPermission,
  InboundScope,
  SpaceView,
} from "@/api/types.ts";
import { Badge, Button, Checkbox, Dialog, Icon, Input, SegmentedControl, Switch, cn, useToast } from "@/design-system/index.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { SpaceChips } from "@/features/spaces/SpaceChips.tsx";

const PREVIEW_RESOURCE = "https://example.local/mcp/external";
const DEFAULT_MEMORY_CONFIG: InboundMemoryConfig = {
  externalMemoryEnabled: false,
  allowedSpaces: [],
};
const PREVIEW_CLIENTS: InboundClientView[] = [
  {
    id: 1,
    name: "Claude Desktop",
    clientId: "inb_demo_claude",
    spaces: [1],
    scopes: ["mcp:read", "mcp:tools"],
    createdAt: "2026-12-18T10:00:00Z",
    lastUsedAt: "2026-12-20T09:15:00Z",
    active: true,
  },
];

const MEMORY_PERMISSION_OPTIONS: readonly { value: InboundMemoryPermission; label: string }[] = [
  { value: "off", label: "Off" },
  { value: "read", label: "Read only" },
  { value: "read_write", label: "Read & write" },
];

function memoryPermissionLabel(scopes: readonly string[]): string {
  if (scopes.includes("memory:write")) return "Memory: Read & write";
  if (scopes.includes("memory:read")) return "Memory: Read only";
  return "Memory: Off";
}

export interface InboundMcpDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  spaces?: readonly SpaceView[];
  onChanged?: () => void;
}

/** Configures outside AI clients calling this server's `/mcp/external` gateway with scoped, revocable bearer tokens. */
export function InboundMcpDialog({ open, onOpenChange, spaces = [], onChanged }: InboundMcpDialogProps) {
  const client = useWorkspace((s) => s.getClient());
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const { pushToast } = useToast();

  const [resource, setResource] = useState(isPreview ? PREVIEW_RESOURCE : "");
  const [clients, setClients] = useState<InboundClientView[]>(isPreview ? PREVIEW_CLIENTS : []);
  const [memoryConfig, setMemoryConfig] = useState<InboundMemoryConfig>(DEFAULT_MEMORY_CONFIG);
  const [savingMemory, setSavingMemory] = useState(false);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const [name, setName] = useState("");
  const [selectedSpaces, setSelectedSpaces] = useState<number[]>([1]);
  const [allowTools, setAllowTools] = useState(true);
  const [memoryPermission, setMemoryPermission] = useState<InboundMemoryPermission>("off");
  const [creating, setCreating] = useState(false);
  const [created, setCreated] = useState<InboundClientCreated | null>(null);
  const [revokingId, setRevokingId] = useState<number | null>(null);
  const [copied, setCopied] = useState<"url" | "token" | null>(null);

  const load = useCallback(async () => {
    if (isPreview) {
      setResource(PREVIEW_RESOURCE);
      setClients(PREVIEW_CLIENTS);
      setMemoryConfig(DEFAULT_MEMORY_CONFIG);
      return;
    }
    if (!client) return;
    setLoading(true);
    setError(null);
    try {
      const [page, mem] = await Promise.all([client.listInboundClients(), client.getInboundMemoryConfig()]);
      setResource(page.resource);
      setClients(page.clients);
      setMemoryConfig(mem);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not load external AI access grants.");
    } finally {
      setLoading(false);
    }
  }, [client, isPreview]);

  useEffect(() => {
    if (!open) return;
    setCreated(null);
    setName("");
    setSelectedSpaces([1]);
    setAllowTools(true);
    setMemoryPermission("off");
    setError(null);
    load().catch(() => undefined);
  }, [load, open]);

  const spaceName = (id: number) => spaces.find((s) => s.id === id)?.name ?? (id === 1 ? "Personal" : `Space ${id}`);

  const copyText = async (value: string, kind: "url" | "token") => {
    try {
      if (!navigator.clipboard?.writeText) throw new Error("Clipboard unavailable");
      await navigator.clipboard.writeText(value);
      setCopied(kind);
      window.setTimeout(() => setCopied((prev) => (prev === kind ? null : prev)), 2_000);
      pushToast({ title: kind === "url" ? "Copied endpoint URL" : "Copied token", tone: "success" });
    } catch {
      pushToast({ title: "Copy failed — select and copy manually", tone: "warn" });
    }
  };

  const toggleSpace = (id: number) => {
    setSelectedSpaces((prev) => {
      if (prev.includes(id)) return prev.length > 1 ? prev.filter((x) => x !== id) : prev;
      return [...prev, id];
    });
  };

  const persistMemoryConfig = async (next: InboundMemoryConfig) => {
    const previous = memoryConfig;
    setMemoryConfig(next);
    if (isPreview) return;
    if (!client) return;
    setSavingMemory(true);
    setError(null);
    try {
      const saved = await client.updateInboundMemoryConfig(next);
      setMemoryConfig(saved);
      onChanged?.();
    } catch (err) {
      setMemoryConfig(previous);
      setError(err instanceof Error ? err.message : "Could not update external memory sharing.");
    } finally {
      setSavingMemory(false);
    }
  };

  const toggleMemoryMaster = (enabled: boolean) => {
    persistMemoryConfig({ ...memoryConfig, externalMemoryEnabled: enabled }).catch(() => undefined);
  };

  const toggleMemorySpace = (spaceId: number, enabled: boolean) => {
    const currentSpaces = memoryConfig.allowedSpaces ?? [];
    const allowedSpaces = enabled
      ? currentSpaces.includes(spaceId)
        ? currentSpaces
        : [...currentSpaces, spaceId]
      : currentSpaces.filter((id) => id !== spaceId);
    persistMemoryConfig({ ...memoryConfig, allowedSpaces }).catch(() => undefined);
  };

  const createGrant = async () => {
    const trimmed = name.trim();
    if (!trimmed) return;
    const baseScopes: InboundScope[] = allowTools ? ["mcp:read", "mcp:tools"] : ["mcp:read"];
    const memoryScopes: InboundScope[] =
      memoryPermission === "read" ? ["memory:read"] : memoryPermission === "read_write" ? ["memory:read", "memory:write"] : [];
    const scopes: InboundScope[] = [...baseScopes, ...memoryScopes];
    if (isPreview) {
      const previewCreated: InboundClientCreated = {
        client: {
          id: Date.now(),
          name: trimmed,
          clientId: `inb_preview_${trimmed.toLowerCase().replace(/[^a-z0-9]+/g, "_")}`,
          spaces: selectedSpaces,
          scopes,
          createdAt: new Date().toISOString(),
          active: true,
        },
        token: "os_preview_token_shown_once",
        resource: PREVIEW_RESOURCE,
      };
      setClients((prev) => [...prev, previewCreated.client]);
      setCreated(previewCreated);
      setName("");
      setMemoryPermission("off");
      return;
    }
    if (!client) return;
    setCreating(true);
    setError(null);
    try {
      const result = await client.createInboundClient({ name: trimmed, spaces: selectedSpaces, scopes });
      setCreated(result);
      setClients((prev) => [...prev, result.client]);
      setName("");
      setMemoryPermission("off");
      onChanged?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not create access grant.");
    } finally {
      setCreating(false);
    }
  };

  const revokeGrant = async (id: number) => {
    if (isPreview) {
      setClients((prev) => prev.map((c) => (c.id === id ? { ...c, active: false, revokedAt: new Date().toISOString() } : c)));
      return;
    }
    if (!client) return;
    setRevokingId(id);
    setError(null);
    try {
      await client.revokeInboundClient(id);
      setClients((prev) => prev.map((c) => (c.id === id ? { ...c, active: false, revokedAt: new Date().toISOString() } : c)));
      pushToast({ title: "Access revoked", tone: "success" });
      onChanged?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not revoke grant.");
    } finally {
      setRevokingId(null);
    }
  };

  const availableSpaces = spaces.length > 0 ? spaces : [{ id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "" }];

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      size="lg"
      className="max-w-[640px]"
      title="Use your assistant from other AI apps"
      description="Let Claude, ChatGPT, or Cursor call your connection tools through /mcp/external with the same Space isolation and approval rules."
      data-testid="inbound-mcp-dialog"
      footer={
        <div className="flex w-full justify-end">
          <Button variant="secondary" size="lg" onClick={() => onOpenChange(false)}>
            Done
          </Button>
        </div>
      }
    >
      <div className="flex flex-col gap-5">
        {resource && (
          <div>
            <p className="mb-1.5 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">MCP endpoint URL</p>
            <div className="flex items-center gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-3 py-2">
              <code data-testid="inbound-mcp-resource" className="min-w-0 flex-1 truncate font-mono text-caption text-[var(--eh-text)]">
                {resource}
              </code>
              <Button
                size="sm"
                variant="secondary"
                iconLeft={<Icon name={copied === "url" ? "check" : "copy"} className="h-3.5 w-3.5" />}
                onClick={() => {
                  copyText(resource, "url").catch(() => undefined);
                }}
              >
                {copied === "url" ? "Copied" : "Copy"}
              </Button>
            </div>
          </div>
        )}

        <div
          data-testid="inbound-memory-section"
          className="flex flex-col gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)] p-4"
        >
          <div className="flex items-center justify-between gap-2">
            <p className="text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">External memory sharing</p>
            <Badge tone="neutral">{memoryConfig.externalMemoryEnabled ? "On" : "Off"}</Badge>
          </div>
          <div data-testid="inbound-memory-master">
            <Switch
              checked={memoryConfig.externalMemoryEnabled}
              onCheckedChange={toggleMemoryMaster}
              disabled={savingMemory || loading}
              label="Share memory with external AI apps"
              description="Off by default. Turning this off immediately cuts off every active token."
            />
          </div>
          <div className="border-t border-[var(--eh-border-subtle)] pt-3">
            <p className="mb-2 text-caption font-medium text-[var(--eh-text-muted)]">Opted-in Spaces</p>
            <div className="flex flex-col gap-2">
              {availableSpaces.map((space) => {
                const enabled = (memoryConfig.allowedSpaces ?? []).includes(space.id);
                return (
                  <div
                    key={space.id}
                    data-testid={`inbound-memory-space-${space.id}`}
                    className="flex items-center justify-between gap-3 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-2"
                  >
                    <span className="text-list text-[var(--eh-text)]">{space.name}</span>
                    <Switch
                      checked={enabled}
                      disabled={!memoryConfig.externalMemoryEnabled || savingMemory || loading}
                      aria-label={`Allow external memory sharing for ${space.name}`}
                      onCheckedChange={(checked) => toggleMemorySpace(space.id, checked)}
                    />
                  </div>
                );
              })}
            </div>
            <p className="mt-2 text-caption text-[var(--eh-text-faint)]">
              Spaces stay locked until opted in. Sensitive, health, and money facts are always excluded.
            </p>
          </div>
        </div>

        {created && (
          <div
            data-testid="inbound-access-token-card"
            className="flex flex-col gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-heavy)] bg-[var(--eh-surface-raised)] p-3.5"
          >
            <div className="flex items-center justify-between gap-2">
              <span className="text-list font-semibold text-[var(--eh-text)]">Token for {created.client.name}</span>
              <Badge tone="neutral">Shown once</Badge>
            </div>
            <p className="text-caption text-[var(--eh-text-muted)]">
              Save this bearer token in your AI app now. OpenSecond keeps only a hash and cannot show it again.
            </p>
            <div className="flex items-center gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border)] bg-[var(--eh-bg)] px-2.5 py-1.5">
              <code
                data-testid="inbound-access-token"
                className="min-w-0 flex-1 truncate font-mono text-caption text-[var(--eh-text)] select-all"
              >
                {created.token}
              </code>
              <Button
                size="sm"
                variant="primary"
                iconLeft={<Icon name={copied === "token" ? "check" : "copy"} className="h-3.5 w-3.5" />}
                onClick={() => {
                  copyText(created.token, "token").catch(() => undefined);
                }}
              >
                {copied === "token" ? "Copied" : "Copy"}
              </Button>
            </div>
          </div>
        )}

        <div className="flex flex-col gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)] p-4">
          <p className="text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">New client grant</p>
          <Input
            label="Client name"
            data-testid="inbound-mcp-name"
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder="e.g. Claude Desktop"
          />
          <SpaceChips label="Allowed Spaces" spaces={availableSpaces} selected={selectedSpaces} onToggle={toggleSpace} />
          <div className="flex flex-col gap-1.5" data-testid="inbound-mcp-memory-picker">
            <span className="text-caption font-medium text-[var(--eh-text-muted)]">Memory access</span>
            <SegmentedControl
              size="sm"
              aria-label="Memory access permission"
              options={MEMORY_PERMISSION_OPTIONS}
              value={memoryPermission}
              onChange={setMemoryPermission}
            />
          </div>
          <Checkbox
            checked={allowTools}
            onCheckedChange={setAllowTools}
            label="Allow tool actions (subject to approval rules)"
            description="When off, this client gets read-only access (mcp:read)."
          />
          <div className="flex justify-end">
            <Button
              variant="primary"
              size="md"
              data-testid="inbound-mcp-create"
              disabled={!name.trim() || creating}
              loading={creating}
              onClick={() => {
                createGrant().catch(() => undefined);
              }}
            >
              Create token
            </Button>
          </div>
        </div>

        {error && (
          <p role="status" className="text-caption text-[var(--eh-danger-text)]">
            {error}
          </p>
        )}

        <div>
          <p className="mb-1.5 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">
            Active &amp; past grants ({clients.length})
          </p>
          {loading ? (
            <div className="flex items-center gap-2 py-3 text-caption text-[var(--eh-text-muted)]">
              <Icon name="loader" className="h-3.5 w-3.5 animate-spin" />
              Loading grants…
            </div>
          ) : clients.length === 0 ? (
            <p className="rounded-[var(--eh-radius-md)] border border-dashed border-[var(--eh-border)] px-4 py-4 text-caption text-[var(--eh-text-faint)]">
              No external AI clients have access yet.
            </p>
          ) : (
            <div
              data-testid="inbound-mcp-list"
              className="overflow-hidden rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)]"
            >
              {clients.map((item, i) => (
                <div
                  key={item.id}
                  data-testid={`inbound-mcp-row-${item.id}`}
                  className={cn("flex items-center gap-3 px-4 py-3", i > 0 && "border-t border-[var(--eh-border-subtle)]")}
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span
                        className={cn(
                          "text-list font-medium",
                          item.active ? "text-[var(--eh-text)]" : "text-[var(--eh-text-faint)] line-through",
                        )}
                      >
                        {item.name}
                      </span>
                      <Badge tone={item.active ? "success" : "neutral"} dot={item.active}>
                        {item.active ? "Active" : "Revoked"}
                      </Badge>
                      <Badge tone="neutral" data-testid={`inbound-mcp-memory-badge-${item.id}`}>
                        {memoryPermissionLabel(item.scopes)}
                      </Badge>
                    </div>
                    <div className="mt-0.5 flex flex-wrap items-center gap-2 text-caption text-[var(--eh-text-faint)]">
                      <span className="font-mono">{item.clientId}</span>
                      <span>·</span>
                      <span>{item.scopes.join(", ")}</span>
                      <span>·</span>
                      <span>{item.spaces.map(spaceName).join(", ")}</span>
                    </div>
                  </div>
                  {item.active && (
                    <Button
                      variant="ghost"
                      size="sm"
                      data-testid={`inbound-mcp-revoke-${item.id}`}
                      loading={revokingId === item.id}
                      onClick={() => {
                        revokeGrant(item.id).catch(() => undefined);
                      }}
                    >
                      Revoke
                    </Button>
                  )}
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    </Dialog>
  );
}
