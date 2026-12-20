import { useCallback, useEffect, useRef, useState } from "react";
import type { BrowserInfo, BrowserInput, BrowserSession } from "@/api/types.ts";
import { Badge, Button, DropdownMenu, IconButton, Input, TeammateAvatar, cn, useToast, Icon } from "@/design-system/index.ts";
import { teammateRoleFor } from "@/features/connections/ImportTeammateDialog.tsx";
import { PREVIEW_BROWSER } from "@/features/phase4PreviewData.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

const BROWSER_DEVICE_KEY = "opensecond.browser.deviceId";

function getOrCreateBrowserDevice(): string {
  if (typeof window !== "undefined") {
    const existing = window.localStorage.getItem(BROWSER_DEVICE_KEY);
    if (existing && /^[A-Za-z0-9_-]{8,64}$/.test(existing)) return existing;
  }
  const bytes = new Uint8Array(16);
  if (typeof crypto !== "undefined" && typeof crypto.getRandomValues === "function") {
    crypto.getRandomValues(bytes);
  }
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
  const id = `zd-${hex}`;
  if (typeof window !== "undefined") {
    window.localStorage.setItem(BROWSER_DEVICE_KEY, id);
  }
  return id;
}

const EMPTY_BROWSER_INFO: BrowserInfo = {
  connected: false,
  url: "",
  title: "Remote Browser",
  control: "agent",
  driver: null,
  handoff: null,
  device: null,
  tabs: [],
  fileRequest: null,
  chromeUI: false,
};

/** Live remote browser view with URL/tabs bar, Handoff / Takeback controls, live frame stream, and input/upload forwarding. */
export function BrowserPage() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const isPreview = connectionMode === "preview";

  const [deviceId] = useState<string>(() => getOrCreateBrowserDevice());
  const [info, setInfo] = useState<BrowserInfo>(() => state?.browser ?? (isPreview ? PREVIEW_BROWSER : EMPTY_BROWSER_INFO));
  const [session, setSession] = useState<BrowserSession | null>(null);
  const [frameUrl, setFrameUrl] = useState<string | null>(null);
  const [urlInput, setUrlInput] = useState(info.url);
  const [addressFocused, setAddressFocused] = useState(false);
  const [typeDraft, setTypeDraft] = useState("");
  const [lastForwardedInput, setLastForwardedInput] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [showIdleControls, setShowIdleControls] = useState(false);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (state?.browser) {
      setInfo(state.browser);
      if (!addressFocused) setUrlInput(state.browser.url);
    } else if (!isPreview) {
      setInfo(EMPTY_BROWSER_INFO);
      if (!addressFocused) setUrlInput("");
    }
  }, [state?.browser, addressFocused, isPreview]);

  const isMine = info.control === "owner" && (!info.device || info.device === deviceId);
  const isUnclaimed = info.control === "owner" && info.device === "";

  const sendInput = useCallback(
    async (input: BrowserInput) => {
      const client = store.getState().getClient();
      if (!client || connectionMode === "preview") {
        setInfo((prev) => {
          if (input.kind === "takeover") return { ...prev, control: "owner", device: input.device, driver: "You" };
          if (input.kind === "handback") return { ...prev, control: "agent", device: null, driver: "Ember", handoff: null };
          if (input.kind === "go") {
            const target = /^https?:\/\//i.test(input.url) ? input.url : `https://duckduckgo.com/?q=${encodeURIComponent(input.url)}`;
            return { ...prev, url: target, title: input.url };
          }
          if (input.kind === "tab") {
            const nextTabs = (prev.tabs ?? []).map((t) => ({ ...t, active: t.id === input.id }));
            const active = nextTabs.find((t) => t.active);
            return { ...prev, tabs: nextTabs, url: active?.url ?? prev.url, title: active?.title ?? prev.title };
          }
          if (input.kind === "newtab") {
            const nextId = Math.max(0, ...(prev.tabs ?? []).map((t) => t.id)) + 1;
            const nextTabs = [
              ...(prev.tabs ?? []).map((t) => ({ ...t, active: false })),
              { id: nextId, url: "about:blank", title: "New Tab", active: true },
            ];
            return { ...prev, tabs: nextTabs, url: "about:blank", title: "New Tab" };
          }
          if (input.kind === "closetab") {
            const kept = (prev.tabs ?? []).filter((t) => t.id !== (input.id ?? prev.tabs?.find((x) => x.active)?.id));
            if (kept[0]) kept[0] = { ...kept[0], active: true };
            return { ...prev, tabs: kept, url: kept[0]?.url ?? "about:blank", title: kept[0]?.title ?? "New Tab" };
          }
          if (input.kind === "chrome") return { ...prev, chromeUI: input.show };
          return prev;
        });
        return;
      }

      try {
        const updated = await client.browserInput(input);
        setInfo(updated);
        setProblem(null);
      } catch (err) {
        setProblem(err instanceof Error ? err.message : "Browser command failed");
      }
    },
    [connectionMode, store],
  );

  // Auto-claim when Ember asks the user to take over
  useEffect(() => {
    if (isUnclaimed) {
      sendInput({ kind: "takeover", device: deviceId }).catch(() => undefined);
    }
  }, [isUnclaimed, deviceId, sendInput]);

  // Fetch Selkies session whenever ownership or connection changes
  useEffect(() => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") return;
    let cancelled = false;
    client
      .browserSession(deviceId)
      .then((res) => {
        if (!cancelled) setSession(res);
      })
      .catch(() => {
        if (!cancelled) setSession(null);
      });
    return () => {
      cancelled = true;
    };
  }, [deviceId, isMine, connectionMode, store]);

  // Poll live JPEG frame fallback when watching agent or non-embeddable session
  useEffect(() => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") return undefined;
    if (isMine) {
      setFrameUrl((prev) => {
        if (prev) URL.revokeObjectURL(prev);
        return null;
      });
      return undefined;
    }

    let cancelled = false;
    const fetchFrame = async () => {
      try {
        const blob = await client.fetchBrowserFrame();
        if (cancelled) return;
        if (!blob) {
          setFrameUrl((prev) => {
            if (prev) URL.revokeObjectURL(prev);
            return null;
          });
          return;
        }
        const nextUrl = URL.createObjectURL(blob);
        setFrameUrl((prev) => {
          if (prev) URL.revokeObjectURL(prev);
          return nextUrl;
        });
      } catch {
        // Keep last frame
      }
    };
    fetchFrame().catch(() => undefined);
    const id = setInterval(() => {
      fetchFrame().catch(() => undefined);
    }, 3_000);
    return () => {
      cancelled = true;
      clearInterval(id);
    };
  }, [isMine, connectionMode, store]);

  // Cmd/Ctrl+Escape gives control back to agent
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key === "Escape" && isMine) {
        e.preventDefault();
        sendInput({ kind: "handback" }).catch(() => undefined);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [isMine, sendInput]);

  const handleViewportClick = (e: React.MouseEvent<HTMLDivElement>) => {
    if (!isPreview || !isMine) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const x = Math.round(((e.clientX - rect.left) / Math.max(1, rect.width)) * 1280);
    const y = Math.round(((e.clientY - rect.top) / Math.max(1, rect.height)) * 800);
    setLastForwardedInput(`Click (${x}, ${y})`);
  };

  const handleViewportWheel = (e: React.WheelEvent<HTMLDivElement>) => {
    if (!isPreview || !isMine) return;
    setLastForwardedInput(`Scroll (${Math.round(e.deltaX)}, ${Math.round(e.deltaY)})`);
  };

  const handleFileUpload = async (file: File) => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setInfo((prev) => ({ ...prev, fileRequest: null }));
      pushToast({ title: `Sent "${file.name}" to browser page`, tone: "success" });
      return;
    }
    try {
      const updated = await client.browserUpload(file, file.name);
      setInfo(updated);
      pushToast({ title: `Uploaded "${file.name}"`, tone: "success" });
    } catch (err) {
      setProblem(err instanceof Error ? err.message : "Upload failed");
    }
  };

  const tabs = info.tabs ?? [];
  const secureSessionUrl = session?.url && /^https:\/\//i.test(session.url) ? session.url : null;
  const isIdleEmpty = !isPreview && !info.connected && !frameUrl && !secureSessionUrl && !isMine && !isUnclaimed && !showIdleControls;
  const statusCopy = isMine
    ? "You're driving"
    : isUnclaimed
      ? "Your assistant asked you to take over"
      : info.control === "owner"
        ? "Driving on your other device"
        : info.driver
          ? `${info.driver} is driving${info.task ? ` · E-${info.task}` : ""}`
          : "Watching";

  return (
    <div data-testid="browser-page" className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--eh-bg)]">
      {isIdleEmpty ? (
        <div data-testid="browser-idle-state" className="flex flex-1 flex-col items-center justify-center gap-4 px-6 py-12 text-center">
          <div className="flex h-12 w-12 items-center justify-center rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]">
            <Icon name="globe" className="h-5 w-5 text-[var(--eh-text)]" />
          </div>
          <div className="flex max-w-[420px] flex-col gap-1.5">
            <h2 className="text-chat font-semibold text-[var(--eh-text)]">No browser session active</h2>
            <p className="text-caption leading-relaxed text-[var(--eh-text-muted)]">
              Start a live browser session when you want Ember to browse alongside you or hand off a page for you to drive.
            </p>
          </div>
          {problem && (
            <div className="rounded-[var(--eh-radius-md)] bg-[var(--eh-danger-soft)] px-3 py-1.5 text-caption text-[var(--eh-danger-text)]">
              {problem}
            </div>
          )}
          <div className="flex flex-wrap items-center justify-center gap-2">
            <Button
              size="sm"
              variant="primary"
              data-testid="browser-start-session-btn"
              iconLeft={<Icon name="play" className="h-3.5 w-3.5" />}
              onClick={() => {
                sendInput({ kind: "takeover", device: deviceId }).catch(() => undefined);
              }}
            >
              Start browser session
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setShowIdleControls(true)}>
              Show controls
            </Button>
          </div>
        </div>
      ) : (
        <>
          {/* Browser Navigation Toolbar */}
          <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3.5 py-2">
            <div className="flex items-center gap-1">
              <IconButton
                size="sm"
                variant="ghost"
                aria-label="Back"
                disabled={!isMine}
                icon={<Icon name="arrow-left" className="h-3.5 w-3.5" />}
                onClick={() => {
                  sendInput({ kind: "back" }).catch(() => undefined);
                }}
              />
              <IconButton
                size="sm"
                variant="ghost"
                aria-label="Forward"
                disabled={!isMine}
                icon={<Icon name="arrow-right" className="h-3.5 w-3.5" />}
                onClick={() => {
                  sendInput({ kind: "forward" }).catch(() => undefined);
                }}
              />
              <IconButton
                size="sm"
                variant="ghost"
                aria-label="Reload"
                disabled={!isMine}
                icon={<Icon name="refresh" className="h-3.5 w-3.5" />}
                onClick={() => {
                  sendInput({ kind: "reload" }).catch(() => undefined);
                }}
              />
            </div>

            {/* Address Bar */}
            <form
              className="flex min-w-[240px] flex-1 max-w-[600px] items-center"
              onSubmit={(e) => {
                e.preventDefault();
                if (isMine && urlInput.trim()) {
                  sendInput({ kind: "go", url: urlInput.trim() }).catch(() => undefined);
                }
              }}
            >
              <Input
                inputSize="sm"
                value={isMine ? (addressFocused ? urlInput : info.url) : info.url}
                readOnly={!isMine}
                leading={
                  info.url.startsWith("https://") ? (
                    <Icon name="lock" className="h-3.5 w-3.5 text-[var(--eh-success)]" />
                  ) : (
                    <Icon name="globe" className="h-3.5 w-3.5" />
                  )
                }
                onFocus={() => {
                  setAddressFocused(true);
                  setUrlInput(info.url === "about:blank" ? "" : info.url);
                }}
                onBlur={() => setAddressFocused(false)}
                onChange={(e) => setUrlInput(e.target.value)}
                placeholder="Search or enter website"
              />
            </form>

            {/* Tabs, More, Takeover/Give back */}
            <div className="flex items-center gap-1.5">
              <DropdownMenu
                align="end"
                aria-label="Browser tabs"
                trigger={({ toggle, ...aria }) => (
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={!isMine}
                    iconLeft={<Icon name="layers" className="h-3.5 w-3.5" />}
                    onClick={toggle}
                    {...aria}
                  >
                    {Math.max(1, Math.min(50, tabs.length))}
                  </Button>
                )}
                items={[
                  ...tabs.map((tab) => ({
                    id: `tab-${tab.id}`,
                    label: `${tab.active ? "✓ " : ""}${tab.title || tab.url}`,
                    onSelect: () => {
                      sendInput({ kind: "tab", id: tab.id }).catch(() => undefined);
                    },
                  })),
                  {
                    id: "newtab",
                    label: "New tab",
                    onSelect: () => {
                      sendInput({ kind: "newtab" }).catch(() => undefined);
                    },
                  },
                  {
                    id: "closetab",
                    label: "Close current tab",
                    onSelect: () => {
                      const active = tabs.find((t) => t.active);
                      sendInput({ kind: "closetab", id: active?.id }).catch(() => undefined);
                    },
                  },
                ]}
              />

              <DropdownMenu
                align="end"
                aria-label="Browser options"
                trigger={({ toggle, ...aria }) => (
                  <IconButton
                    size="sm"
                    variant="ghost"
                    aria-label="Browser options"
                    icon={<Icon name="more-horizontal" className="h-4 w-4" />}
                    onClick={toggle}
                    {...aria}
                  />
                )}
                items={[
                  {
                    id: "chrome-ui",
                    label: info.chromeUI ? "Hide Chrome controls" : "Show Chrome controls",
                    disabled: !isMine,
                    onSelect: () => {
                      sendInput({ kind: "chrome", show: !info.chromeUI }).catch(() => undefined);
                    },
                  },
                  {
                    id: "open-external",
                    label: "Open live view in system browser",
                    disabled: !secureSessionUrl,
                    onSelect: () => {
                      if (secureSessionUrl)
                        getDesktopBridge()
                          .shell.openExternal(secureSessionUrl)
                          .catch(() => undefined);
                    },
                  },
                ]}
              />

              {isMine ? (
                <Button
                  size="sm"
                  variant="primary"
                  data-testid="browser-handback-btn"
                  iconLeft={<Icon name="undo" className="h-3.5 w-3.5" />}
                  onClick={() => {
                    sendInput({ kind: "handback" }).catch(() => undefined);
                  }}
                >
                  Give back
                </Button>
              ) : (
                <Button
                  size="sm"
                  variant="primary"
                  data-testid="browser-takeover-btn"
                  iconLeft={<Icon name="hand" className="h-3.5 w-3.5" />}
                  onClick={() => {
                    sendInput({ kind: "takeover", device: deviceId }).catch(() => undefined);
                  }}
                >
                  Take over
                </Button>
              )}
            </div>
          </div>

          {/* Status + Handoff + File Request Row */}
          <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-4 py-1.5 text-caption">
            <div className="flex items-center gap-2">
              {!isMine && info.control !== "owner" && (info.driver || isUnclaimed) && (
                <TeammateAvatar
                  role={info.driver ? teammateRoleFor(info.driver) : "lead"}
                  state={isUnclaimed ? "waiting" : "working"}
                  size={22}
                  decorative
                />
              )}
              <Badge tone={isMine || isUnclaimed ? "accent" : info.driver ? "info" : "neutral"} dot>
                {statusCopy}
              </Badge>
              {isMine && info.handoff && <span className="text-[var(--eh-text)]">Ask: {info.handoff} · Give back when done</span>}
              {lastForwardedInput && isMine && (
                <Badge tone="neutral" variant="outline">
                  <Icon name="pointer-click" className="mr-1 h-3 w-3" />
                  {lastForwardedInput}
                </Badge>
              )}
            </div>

            {info.fileRequest && (
              <div className="flex items-center gap-2">
                <Icon name="paperclip" className="h-3.5 w-3.5 text-[var(--eh-text)]" />
                <span className="text-[var(--eh-text)]">The page wants a file</span>
                <input
                  ref={fileInputRef}
                  type="file"
                  className="hidden"
                  onChange={(e) => {
                    const file = e.target.files?.[0];
                    if (file) handleFileUpload(file).catch(() => undefined);
                  }}
                />
                <Button size="sm" variant="secondary" onClick={() => fileInputRef.current?.click()}>
                  Choose…
                </Button>
              </div>
            )}
          </div>

          {problem && (
            <div className="flex items-center gap-2 bg-[var(--eh-danger-soft)] px-4 py-1.5 text-caption text-[var(--eh-danger-text)]">
              <Icon name="triangle-alert" className="h-3.5 w-3.5" />
              <span>{problem}</span>
            </div>
          )}

          {/* Viewport */}
          <div
            onClick={handleViewportClick}
            onWheel={handleViewportWheel}
            className="relative flex min-h-0 flex-1 flex-col items-center justify-center overflow-hidden bg-[var(--eh-bg)] p-4"
          >
            {secureSessionUrl ? (
              <iframe
                title="Live Remote Browser"
                src={secureSessionUrl}
                className="h-full w-full rounded-[10px] border border-[var(--eh-border)] bg-[var(--eh-bg)]"
              />
            ) : frameUrl ? (
              <img
                src={frameUrl}
                alt="Remote browser frame"
                className="max-h-full max-w-full rounded-[10px] border border-[var(--eh-border)] object-contain shadow-[var(--eh-shadow-md)]"
              />
            ) : (
              <div className="flex h-full w-full max-w-[960px] flex-col overflow-hidden rounded-[12px] border border-[var(--eh-border)] bg-[var(--eh-bg)] shadow-[var(--eh-shadow-md)]">
                <div className="flex items-center justify-between border-b border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3.5 py-2 text-caption">
                  <div className="flex items-center gap-2 truncate">
                    <Icon name="globe" className="h-3.5 w-3.5 text-[var(--eh-text)]" />
                    <span className="truncate font-semibold text-[var(--eh-text)]">{info.title}</span>
                    <span className="truncate font-mono text-micro text-[var(--eh-text-faint)]">{info.url}</span>
                  </div>
                  <div className="flex items-center gap-1">
                    {tabs.map((t) => (
                      <button
                        key={t.id}
                        type="button"
                        disabled={!isMine}
                        onClick={(e) => {
                          e.stopPropagation();
                          sendInput({ kind: "tab", id: t.id }).catch(() => undefined);
                        }}
                        className={cn(
                          "inline-flex items-center gap-1 rounded px-2 py-0.5 text-micro",
                          t.active
                            ? "bg-[var(--eh-selected-bg)] font-semibold text-[var(--eh-text)]"
                            : "text-[var(--eh-text-muted)] hover:bg-[var(--eh-hover)]",
                        )}
                      >
                        <span className="max-w-[110px] truncate">{t.title}</span>
                        {tabs.length > 1 && isMine && (
                          <Icon
                            name="x"
                            className="h-3 w-3 opacity-70"
                            onClick={(ev) => {
                              ev.stopPropagation();
                              sendInput({ kind: "closetab", id: t.id }).catch(() => undefined);
                            }}
                          />
                        )}
                      </button>
                    ))}
                  </div>
                </div>

                <div className="flex flex-1 flex-col items-center justify-center gap-3 p-8 text-center">
                  <Icon name="globe" className="h-8 w-8 text-[var(--eh-text)]" />
                  <div className="text-body font-semibold text-[var(--eh-text)]">{info.title}</div>
                  <p className="max-w-[460px] text-caption text-[var(--eh-text-muted)]">
                    {!info.connected && !isPreview
                      ? "No remote browser session is active right now. Start a browser task or use Take over to launch one."
                      : isMine
                        ? "You have control of the remote browser. Use the WebRTC viewer or toolbar navigation controls above."
                        : "Live remote Chromium stream attaches here over HTTPS WebRTC or 3s authenticated JPEG frames."}
                  </p>
                  {session?.url && !secureSessionUrl && (
                    <Button
                      size="sm"
                      variant="secondary"
                      iconLeft={<Icon name="external-link" className="h-3.5 w-3.5" />}
                      onClick={() => {
                        getDesktopBridge()
                          .shell.openExternal(session.url!)
                          .catch(() => undefined);
                      }}
                    >
                      Open stream URL externally
                    </Button>
                  )}
                </div>

                {/* Interactive Input Forwarding Bar in Preview mode only (live sessions stream via WebRTC) */}
                {isPreview && isMine && (
                  <div
                    onClick={(e) => e.stopPropagation()}
                    className="flex flex-wrap items-center gap-2 border-t border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3.5 py-2"
                  >
                    <form
                      className="flex min-w-[220px] flex-1 items-center gap-2"
                      onSubmit={(e) => {
                        e.preventDefault();
                        if (!typeDraft.trim()) return;
                        setLastForwardedInput(`Typed "${typeDraft.trim()}"`);
                        setTypeDraft("");
                      }}
                    >
                      <Input
                        inputSize="sm"
                        value={typeDraft}
                        onChange={(e) => setTypeDraft(e.target.value)}
                        placeholder="Forward text input to focused remote element…"
                      />
                      <Button type="submit" size="sm" variant="secondary" disabled={!typeDraft.trim()}>
                        Type
                      </Button>
                    </form>
                    <Button
                      size="sm"
                      variant="ghost"
                      iconLeft={<Icon name="chevron-up" className="h-3.5 w-3.5" />}
                      onClick={() => setLastForwardedInput("Scroll up (-240px)")}
                    >
                      Scroll Up
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      iconLeft={<Icon name="chevron-down" className="h-3.5 w-3.5" />}
                      onClick={() => setLastForwardedInput("Scroll down (+240px)")}
                    >
                      Scroll Down
                    </Button>
                  </div>
                )}
              </div>
            )}
          </div>
        </>
      )}
    </div>
  );
}
