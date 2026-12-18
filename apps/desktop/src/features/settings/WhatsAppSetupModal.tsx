import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { SetupItem, WhatsAppLink, WhatsAppState } from "@/api/types.ts";
import { Badge, Button, Dialog, Icon, Input, Switch, Tab, TabList, TabPanel, Tabs, useToast } from "@/design-system/index.ts";
import { PREVIEW_WHATSAPP } from "@/features/phase4PreviewData.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { QrMatrixSvg } from "./QrMatrixSvg.tsx";

export interface WhatsAppSetupModalProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  whatsapp: WhatsAppState | null;
  waSetupState: SetupItem["state"] | null;
  hubBaseUrl: string;
  isPreview: boolean;
  onStateUpdated: (next: WhatsAppState) => void;
  onRefreshAll: () => Promise<void>;
}

const POLL_INTERVAL_MS = 3_000;

function isWhatsAppLink(res: unknown): res is WhatsAppLink {
  return typeof res === "object" && res !== null && "text" in res && !("ok" in res);
}

function waConnectionBadge(whatsapp: WhatsAppState | null): {
  label: string;
  tone: "success" | "warn" | "danger" | "neutral";
} {
  if (!whatsapp) {
    return { label: "Not linked", tone: "neutral" };
  }
  if (whatsapp.state === "open") {
    return { label: whatsapp.number ? `Connected · ${whatsapp.number}` : "Connected", tone: "success" };
  }
  if (whatsapp.linking || whatsapp.state === "linking") {
    return { label: "Linking…", tone: "warn" };
  }
  if (whatsapp.error) {
    return { label: "Attention needed", tone: "danger" };
  }
  return { label: whatsapp.state ? `Status: ${whatsapp.state}` : "Needs linking", tone: "warn" };
}

function chatStatusTone(status: string): "success" | "warn" | "neutral" {
  if (status === "allowed") return "success";
  if (status === "pending") return "warn";
  return "neutral";
}

/** 1-click guided WhatsApp QR & phone-pairing setup modal wired directly to `/api/whatsapp`. */
export function WhatsAppSetupModal({
  open,
  onOpenChange,
  whatsapp,
  waSetupState,
  hubBaseUrl,
  isPreview,
  onStateUpdated,
  onRefreshAll,
}: WhatsAppSetupModalProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const bridge = useMemo(() => getDesktopBridge(), []);

  const [activeTab, setActiveTab] = useState<"qr" | "phone">("qr");
  const [waPhone, setWaPhone] = useState("");
  const [waBusy, setWaBusy] = useState(false);
  const [refreshingStatus, setRefreshingStatus] = useState(false);
  const [waLinkResult, setWaLinkResult] = useState<WhatsAppLink | null>(null);
  const [requestError, setRequestError] = useState<string | null>(null);

  const wasOpenRef = useRef(false);
  const pollingInFlightRef = useRef(false);

  const copyText = (value: string, label: string) => {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      navigator.clipboard.writeText(value).catch(() => undefined);
    }
    pushToast({ title: `Copied ${label}`, tone: "info" });
  };

  const refreshStatus = useCallback(async () => {
    const client = store.getState().getClient();
    if (!client || isPreview) return;
    setRefreshingStatus(true);
    try {
      const next = await client.getWhatsApp();
      onStateUpdated(next);
    } catch (err) {
      pushToast({
        title: "Could not refresh WhatsApp status",
        description: err instanceof Error ? err.message : "Error",
        tone: "danger",
      });
    } finally {
      setRefreshingStatus(false);
    }
  }, [isPreview, onStateUpdated, pushToast, store]);

  const requestLink = useCallback(
    async (kind: "qr" | "link") => {
      const phone = waPhone.trim();
      if (kind === "link" && !phone) {
        setWaLinkResult({
          need: "phone",
          text: "Enter the assistant's phone number with its country code (for example +15550100101).",
        });
        pushToast({ title: "Enter a phone number with country code first", tone: "warn" });
        return;
      }

      const client = store.getState().getClient();
      if (!client || isPreview) {
        setRequestError(null);
        setWaLinkResult(
          kind === "qr"
            ? {
                qr: `${hubBaseUrl}/wa/preview-token`,
                text: "Scan this one-time QR page to link the assistant's WhatsApp number.",
              }
            : {
                code: "ABCD-1234",
                text: `Pairing code for ${phone}: ABCD-1234 (enter in WhatsApp > Linked Devices).`,
              },
        );
        return;
      }

      setWaBusy(true);
      setRequestError(null);
      try {
        const res = await client.whatsappAction(kind === "qr" ? { kind: "qr" } : { kind: "link", phone });
        if (isWhatsAppLink(res)) {
          setWaLinkResult(res);
          if (res.error) {
            pushToast({ title: "WhatsApp linking issue", description: res.error, tone: "warn" });
          }
        }
        const nextState = await client.getWhatsApp().catch(() => null);
        if (nextState) {
          onStateUpdated(nextState);
        }
      } catch (err) {
        const msg = err instanceof Error ? err.message : "WhatsApp request failed";
        setRequestError(msg);
        pushToast({ title: "WhatsApp linking failed", description: msg, tone: "danger" });
      } finally {
        setWaBusy(false);
      }
    },
    [hubBaseUrl, isPreview, onStateUpdated, pushToast, store, waPhone],
  );

  const handleToggleSwitch = async (on: boolean) => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      onStateUpdated(whatsapp ? { ...whatsapp, on } : { ...PREVIEW_WHATSAPP, on });
      pushToast({ title: on ? "WhatsApp replies enabled" : "WhatsApp replies paused", tone: "info" });
      return;
    }
    setWaBusy(true);
    try {
      await client.whatsappAction({ kind: on ? "on" : "off", by: "desktop" });
      const next = await client.getWhatsApp();
      onStateUpdated(next);
      pushToast({ title: on ? "WhatsApp replies enabled" : "WhatsApp replies paused", tone: "success" });
    } catch (err) {
      pushToast({
        title: "Could not update WhatsApp switch",
        description: err instanceof Error ? err.message : "Error",
        tone: "danger",
      });
    } finally {
      setWaBusy(false);
    }
  };

  // Trigger 1-click QR generation automatically on modal open when not already linked.
  useEffect(() => {
    const wasOpen = wasOpenRef.current;
    wasOpenRef.current = open;
    if (!open || wasOpen) return;

    setActiveTab("qr");
    setRequestError(null);
    if (whatsapp?.state !== "open" && !(waSetupState === "off" && !whatsapp)) {
      requestLink("qr").catch(() => undefined);
    }
  }, [open, requestLink, waSetupState, whatsapp]);

  // Live poll GET /api/whatsapp while modal is open and awaiting link completion.
  useEffect(() => {
    if (!open || isPreview || whatsapp?.state === "open") return undefined;
    const client = store.getState().getClient();
    if (!client) return undefined;

    let cancelled = false;
    const timer = window.setInterval(() => {
      if (cancelled || pollingInFlightRef.current) return;
      pollingInFlightRef.current = true;
      client
        .getWhatsApp()
        .then((next) => {
          if (cancelled) return;
          onStateUpdated(next);
          if (next.state === "open") {
            pushToast({
              title: "WhatsApp connected",
              description: next.number ? `Linked as ${next.number}` : "Assistant WhatsApp number is online.",
              tone: "success",
            });
            onRefreshAll().catch(() => undefined);
          }
        })
        .catch(() => undefined)
        .finally(() => {
          pollingInFlightRef.current = false;
        });
    }, POLL_INTERVAL_MS);

    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [isPreview, onRefreshAll, onStateUpdated, open, pushToast, store, whatsapp?.state]);

  const repliesOn = whatsapp?.on ?? true;
  const statusBadge = waConnectionBadge(whatsapp);
  const daemonNotConfigured =
    (waSetupState === "off" && !whatsapp) ||
    Boolean(waLinkResult?.error && /not running|isn't running|not configured/i.test(waLinkResult.error));
  const chats = whatsapp?.chats ?? [];
  const recentSent = whatsapp?.sent ?? [];

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      size="lg"
      title="WhatsApp Setup & Kill Switch"
      description="Link your assistant's own WhatsApp number via 1-click QR or phone pairing code, manage allow-listed chats, and pause replies anytime."
      footer={
        <Button size="sm" variant="secondary" onClick={() => onOpenChange(false)}>
          Close
        </Button>
      }
    >
      <div data-testid="whatsapp-setup-modal" className="flex flex-col gap-4">
        {/* Live Connection Status Header */}
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3">
          <div className="flex flex-wrap items-center gap-2">
            <Badge data-testid="whatsapp-modal-status" tone={statusBadge.tone} dot>
              {statusBadge.label}
            </Badge>
            <Badge tone={repliesOn ? "success" : "neutral"}>{repliesOn ? "Replies ON" : "Replies PAUSED"}</Badge>
            {whatsapp?.linking && whatsapp.state !== "open" && (
              <span className="text-caption text-[var(--eh-text-muted)]">Waiting for phone scan…</span>
            )}
          </div>
          <Button
            size="sm"
            variant="ghost"
            loading={refreshingStatus}
            iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
            onClick={() => {
              refreshStatus().catch(() => undefined);
            }}
          >
            Refresh status
          </Button>
        </div>

        {/* Daemon Error / Env Guidance */}
        {whatsapp?.error && (
          <div
            data-testid="whatsapp-error-banner"
            className="rounded-[var(--eh-radius-sm)] border border-[var(--eh-danger)]/35 bg-[var(--eh-danger-soft)] px-3 py-2 text-caption text-[var(--eh-danger-text)]"
          >
            {whatsapp.error}
          </div>
        )}

        {daemonNotConfigured && (
          <div
            data-testid="whatsapp-daemon-guidance"
            className="flex flex-col gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-warn)]/35 bg-[var(--eh-warn-soft)] p-3 text-caption"
          >
            <div className="font-semibold text-[var(--eh-text)]">WhatsApp daemon setup</div>
            <p className="text-[var(--eh-text-muted)]">
              Ensure the WhatsApp bridge daemon is running and configured on your Central Hut before linking:
            </p>
            <div className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-2.5 py-1.5">
              <code className="min-w-0 flex-1 overflow-x-auto whitespace-nowrap font-mono text-caption text-[var(--eh-text)] select-all">
                OPENSECOND_WHATSAPP_URL=http://127.0.0.1:18995
              </code>
              <Button
                size="sm"
                variant="ghost"
                onClick={() => copyText("OPENSECOND_WHATSAPP_URL=http://127.0.0.1:18995", "WhatsApp env snippet")}
              >
                Copy
              </Button>
            </div>
          </div>
        )}

        {/* QR & Phone Pairing Tabs */}
        <Tabs value={activeTab} onValueChange={(next) => setActiveTab(next === "phone" ? "phone" : "qr")} variant="pill">
          <TabList aria-label="WhatsApp linking method">
            <Tab value="qr">Scan QR</Tab>
            <Tab value="phone">Phone Pairing Code</Tab>
          </TabList>

          <TabPanel value="qr" className="flex flex-col gap-3">
            {waBusy && !waLinkResult && (
              <div
                data-testid="whatsapp-qr-loading"
                className="flex items-center gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] p-4 text-caption text-[var(--eh-text-muted)]"
              >
                <Icon name="loader" className="h-4 w-4 animate-spin text-[var(--eh-text)]" />
                <span>Requesting one-time WhatsApp QR link from Central Hut…</span>
              </div>
            )}

            {waLinkResult?.qr && (
              <div
                data-testid="whatsapp-link-result"
                className="flex flex-wrap items-start gap-4 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] p-3.5"
              >
                <QrMatrixSvg value={waLinkResult.qr} sizePx={136} label="WhatsApp linking QR" />
                <div className="flex min-w-0 flex-1 flex-col gap-2">
                  <div className="text-list font-semibold text-[var(--eh-text)]">{waLinkResult.text}</div>
                  <p className="text-caption leading-relaxed text-[var(--eh-text-muted)]">
                    Central Hut serves the live auto-refreshing WhatsApp QR at this one-time link (valid ~10 minutes). Open it on screen and
                    scan with <strong>WhatsApp Business → Settings → Linked devices → Link a device</strong>.
                  </p>
                  <div className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-2.5 py-1.5">
                    <code className="min-w-0 flex-1 truncate font-mono text-caption text-[var(--eh-text)] select-all">
                      {waLinkResult.qr}
                    </code>
                  </div>
                  <div className="flex flex-wrap items-center gap-2">
                    <Button
                      size="sm"
                      variant="primary"
                      iconLeft={<Icon name="external-link" className="h-3.5 w-3.5" />}
                      onClick={() => {
                        bridge.shell.openExternal(waLinkResult.qr!).catch(() => undefined);
                      }}
                    >
                      Open live QR page
                    </Button>
                    <Button size="sm" variant="secondary" onClick={() => copyText(waLinkResult.qr!, "QR link")}>
                      Copy link
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      loading={waBusy}
                      iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
                      onClick={() => {
                        requestLink("qr").catch(() => undefined);
                      }}
                    >
                      Refresh QR link
                    </Button>
                  </div>
                </div>
              </div>
            )}

            {waLinkResult?.need === "phone" && (
              <div
                data-testid="whatsapp-need-phone"
                className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-warn)]/35 bg-[var(--eh-warn-soft)] px-3 py-2 text-caption text-[var(--eh-warn-text)]"
              >
                <span>{waLinkResult.text}</span>
                <Button size="sm" variant="secondary" onClick={() => setActiveTab("phone")}>
                  Enter phone number
                </Button>
              </div>
            )}

            {(waLinkResult?.error || requestError) && (
              <div
                data-testid="whatsapp-link-error"
                className="flex flex-col gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-danger)]/35 bg-[var(--eh-danger-soft)] p-3 text-caption text-[var(--eh-danger-text)]"
              >
                <div>{waLinkResult?.error ?? requestError}</div>
                <div className="flex flex-wrap items-center gap-2">
                  <Button
                    size="sm"
                    variant="secondary"
                    loading={waBusy}
                    onClick={() => {
                      requestLink("qr").catch(() => undefined);
                    }}
                  >
                    Retry QR
                  </Button>
                  <Button size="sm" variant="ghost" onClick={() => setActiveTab("phone")}>
                    Use phone pairing code
                  </Button>
                </div>
              </div>
            )}

            {!waBusy && !waLinkResult?.qr && !waLinkResult?.error && !waLinkResult?.need && !requestError && (
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] p-3">
                <span className="text-caption text-[var(--eh-text-muted)]">
                  {whatsapp?.state === "open"
                    ? `WhatsApp is currently linked${whatsapp.number ? ` as ${whatsapp.number}` : ""}. Generate a new QR link only if re-linking.`
                    : "Generate a one-time WhatsApp QR link to pair your assistant's number."}
                </span>
                <Button
                  size="sm"
                  variant="primary"
                  loading={waBusy}
                  onClick={() => {
                    requestLink("qr").catch(() => undefined);
                  }}
                >
                  Generate QR link
                </Button>
              </div>
            )}
          </TabPanel>

          <TabPanel value="phone" className="flex flex-col gap-3">
            <div className="flex flex-wrap items-end gap-2">
              <div className="min-w-[200px] flex-1">
                <Input
                  label="Assistant WhatsApp number (with country code)"
                  inputSize="sm"
                  monospace
                  value={waPhone}
                  onChange={(e) => setWaPhone(e.target.value)}
                  placeholder="+15550100101"
                />
              </div>
              <Button
                size="sm"
                variant="primary"
                loading={waBusy}
                onClick={() => {
                  requestLink("link").catch(() => undefined);
                }}
              >
                Get pairing code
              </Button>
            </div>

            {waLinkResult?.code && (
              <div
                data-testid="whatsapp-pairing-code"
                className="flex flex-col gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] p-3.5"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="font-mono text-section-title font-semibold tracking-widest text-[var(--eh-text)]">
                    {waLinkResult.code}
                  </span>
                  <Button size="sm" variant="secondary" onClick={() => copyText(waLinkResult.code!, "WhatsApp pairing code")}>
                    Copy code
                  </Button>
                </div>
                <div className="text-caption text-[var(--eh-text)]">{waLinkResult.text}</div>
                <p className="text-caption text-[var(--eh-text-muted)]">
                  Open <strong>WhatsApp Business → Settings → Linked devices → Link a device → Link with phone number instead</strong>.
                </p>
              </div>
            )}

            {waLinkResult?.need === "phone" && !waLinkResult.code && (
              <div className="rounded-[var(--eh-radius-sm)] border border-[var(--eh-warn)]/35 bg-[var(--eh-warn-soft)] px-3 py-2 text-caption text-[var(--eh-warn-text)]">
                {waLinkResult.text}
              </div>
            )}

            {(waLinkResult?.error || requestError) && (
              <div className="rounded-[var(--eh-radius-sm)] border border-[var(--eh-danger)]/35 bg-[var(--eh-danger-soft)] px-3 py-2 text-caption text-[var(--eh-danger-text)]">
                {waLinkResult?.error ?? requestError}
              </div>
            )}
          </TabPanel>
        </Tabs>

        {/* Kill Switch */}
        <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3">
          <Switch
            checked={repliesOn}
            disabled={waBusy}
            onCheckedChange={(checked) => {
              handleToggleSwitch(checked).catch(() => undefined);
            }}
            label="Allow WhatsApp replies"
            description="Global kill switch for the assistant's own WhatsApp number across all allow-listed groups and DMs."
          />
        </div>

        {/* Linked Chats */}
        <div className="flex flex-col gap-2" data-testid="whatsapp-linked-chats">
          <div className="text-caption font-semibold text-[var(--eh-text)]">Linked Chats ({chats.length})</div>
          {chats.length === 0 ? (
            <div className="rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-2.5 text-caption text-[var(--eh-text-muted)]">
              No WhatsApp groups or DMs linked yet. Once your number is paired, chats that mention your assistant appear here for approval.
            </div>
          ) : (
            <div className="flex max-h-[180px] flex-col divide-y divide-[var(--eh-border-subtle)] overflow-y-auto rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)]">
              {chats.map((chat) => (
                <div key={chat.id} className="flex flex-wrap items-center justify-between gap-2 px-3 py-2">
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="text-caption font-semibold text-[var(--eh-text)]">{chat.name}</span>
                      <Badge tone="neutral">{chat.kind}</Badge>
                      <Badge tone={chatStatusTone(chat.status)}>{chat.status}</Badge>
                    </div>
                    <div className="truncate text-caption text-[var(--eh-text-muted)]">
                      Room: {chat.room}
                      {chat.topics ? ` · Topics: ${chat.topics}` : ""}
                      {chat.task ? ` · ${chat.task}` : ""}
                    </div>
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>

        {/* Recent Sent */}
        {recentSent.length > 0 && (
          <div className="flex flex-col gap-1.5">
            <div className="text-caption font-semibold text-[var(--eh-text-muted)]">Recent sent ({recentSent.length})</div>
            <div className="flex max-h-[110px] flex-col gap-1 overflow-y-auto rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] p-2.5 text-caption">
              {recentSent.slice(0, 5).map((entry, idx) => (
                <div key={`${entry.at ?? idx}-${idx}`} className="truncate text-[var(--eh-text-muted)]">
                  <span className="font-medium text-[var(--eh-text)]">{entry.chat ?? "Chat"}:</span> {entry.text ?? ""}
                </div>
              ))}
            </div>
          </div>
        )}
      </div>
    </Dialog>
  );
}
