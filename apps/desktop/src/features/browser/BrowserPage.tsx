import { Suspense, lazy, useCallback, useEffect, useRef, useState } from "react";
import type { BrowserInfo, BrowserInput, BrowserSession } from "@/api/types.ts";
import { Button, CastTile, Input, cn, useToast, Icon } from "@/design-system/index.ts";
import { WarmButton, WarmLabel, WarmPage, WarmSwitch, WarmTabs } from "@/design-system/warm/Warm.tsx";
import { teammateRoleFor } from "@/features/connections/ImportTeammateDialog.tsx";
import { PREVIEW_BROWSER } from "@/features/phase4PreviewData.ts";
import { WarmPageHeader } from "@/features/shell/WarmPageHeader.tsx";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { useWarmDemo } from "@/state/warmDemo.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { DEMO_BROWSER, DEMO_BROWSER_THREAD } from "./browserDemo.ts";
import "./browser.css";

// The demo's booking page loads only with `?demo=1`.
const LazyBrowserDemoPage = lazy(() => import("./BrowserDemoPage.tsx"));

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

type BrowserTab = "thread" | "context";

function Bolded({ text }: { text: string }) {
  return <>{text.split(/\*\*(.+?)\*\*/).map((part, i) => (i % 2 === 1 ? <b key={i}>{part}</b> : <span key={i}>{part}</span>))}</>;
}

function splitUrl(url: string): { host: string; path: string; secure: boolean } {
  try {
    const u = new URL(url);
    return { host: u.host, path: `${u.pathname === "/" ? "" : u.pathname}${u.search}`, secure: u.protocol === "https:" };
  } catch {
    return { host: url, path: "", secure: false };
  }
}

/**
 * Live browser (W5.3): the teammate's thread on the left (your ask, its steps, "Your turn" when it needs you, a reply
 * box) and the rounded Live card on the right (URL, Take over / Give back, the stream, who is driving). Context holds
 * the tabs and the stream's options. Keeps take-over / give-back, ⌘Esc, frame polling, tabs and upload forwarding.
 */
export function BrowserPage() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const isPreview = connectionMode === "preview";
  const demo = useWarmDemo();
  const [tab, setTab] = useState<BrowserTab>("thread");
  const [wide, setWide] = useState(false);
  const [turnOpen, setTurnOpen] = useState(true);
  const [paused, setPaused] = useState(false);
  const [reply, setReply] = useState("");
  const agentDriver = useRef<string | null>(null);

  const [deviceId] = useState<string>(() => getOrCreateBrowserDevice());
  const [info, setInfo] = useState<BrowserInfo>(() =>
    demo ? DEMO_BROWSER : (state?.browser ?? (isPreview ? PREVIEW_BROWSER : EMPTY_BROWSER_INFO)),
  );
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
    if (demo) return;
    if (state?.browser) {
      setInfo(state.browser);
      if (!addressFocused) setUrlInput(state.browser.url);
    } else if (!isPreview) {
      setInfo(EMPTY_BROWSER_INFO);
      if (!addressFocused) setUrlInput("");
    }
  }, [state?.browser, addressFocused, isPreview, demo]);

  const isMine = info.control === "owner" && (!info.device || info.device === deviceId);
  const isUnclaimed = info.control === "owner" && info.device === "";

  const sendInput = useCallback(
    async (input: BrowserInput) => {
      const client = store.getState().getClient();
      if (!client || connectionMode === "preview") {
        setInfo((prev) => {
          if (input.kind === "takeover") {
            if (prev.driver && prev.driver !== "You") agentDriver.current = prev.driver;
            return { ...prev, control: "owner", device: input.device, driver: "You" };
          }
          if (input.kind === "handback") {
            return { ...prev, control: "agent", device: null, driver: agentDriver.current ?? "OpenSecond", handoff: null };
          }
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

  // Auto-claim when the teammate asks you to take over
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
  const isIdleEmpty =
    !demo && !isPreview && !info.connected && !frameUrl && !secureSessionUrl && !isMine && !isUnclaimed && !showIdleControls;
  const driverName = demo && !isMine ? (info.driver ?? "Scout") : info.driver && info.driver !== "You" ? info.driver : null;
  const role = demo ? DEMO_BROWSER_THREAD.role : teammateRoleFor(driverName ?? agentDriver.current ?? "OpenSecond");
  const statusCopy = isMine
    ? "You're driving"
    : isUnclaimed
      ? `${driverName ?? "Your teammate"} asked you to take over`
      : info.control === "owner"
        ? "Driving on your other device"
        : driverName
          ? `${driverName} is driving`
          : "Watching";
  const { host, path, secure } = splitUrl(info.url ?? "");
  const needsYou = !isMine && (isUnclaimed || Boolean(info.handoff));

  const takeOver = () => {
    sendInput({ kind: "takeover", device: deviceId }).catch(() => undefined);
  };
  const giveBack = () => {
    sendInput({ kind: "handback" }).catch(() => undefined);
  };

  const sendReply = () => {
    const text = reply.trim();
    if (!text) return;
    if (demo || isPreview) {
      setReply("");
      pushToast({ title: `Sent to ${driverName ?? "your teammate"}`, tone: "success" });
      return;
    }
    const rooms = state?.rooms ?? [];
    const room = rooms.find((r) => driverName && r.name.toLowerCase() === driverName.toLowerCase())?.id ?? store.getState().activeRoom;
    store
      .getState()
      .sendPrompt(room, text)
      .then((ok) => {
        if (ok) setReply("");
        pushToast({ title: ok ? `Sent to ${driverName ?? "your teammate"}` : "Couldn't send that", tone: ok ? "success" : "danger" });
      })
      .catch(() => undefined);
  };

  const header = (
    <WarmPageHeader
      testId="browser-header"
      title={demo ? (info.driver ?? "Scout") : (driverName ?? "Browser")}
      subtitle={demo ? `· ${DEMO_BROWSER_THREAD.subtitle}` : info.title ? `· ${info.title}` : undefined}
      actions={
        isIdleEmpty ? null : (
          <WarmTabs<BrowserTab>
            label="Browser view"
            value={tab}
            testId="browser-view"
            options={[
              { id: "thread", label: "Thread" },
              { id: "context", label: "Context" },
            ]}
            onChange={setTab}
          />
        )
      }
    />
  );

  if (isIdleEmpty) {
    return (
      <WarmPage testId="browser-page" look="w5.3">
        {header}
        <div data-testid="browser-idle-state" className="br-idle">
          <div className="grid h-12 w-12 place-items-center rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]">
            <Icon name="globe" className="h-5 w-5 text-[var(--eh-text)]" />
          </div>
          <div className="flex max-w-[420px] flex-col gap-1.5">
            <h2 className="text-chat font-semibold text-[var(--eh-text)]">No browser session yet</h2>
            <p className="wk-sm wk-mt leading-relaxed">
              Start a live browser when you want a teammate to browse alongside you, or to hand a page over for you to drive.
            </p>
          </div>
          {problem && <div className="br-problem">{problem}</div>}
          <div className="flex flex-wrap items-center justify-center gap-2">
            <WarmButton
              size="sm"
              tone="ink"
              data-testid="browser-start-session-btn"
              icon={<Icon name="play" aria-hidden="true" className="h-3.5 w-3.5" />}
              onClick={takeOver}
            >
              Start browser session
            </WarmButton>
            <WarmButton size="sm" tone="quiet" onClick={() => setShowIdleControls(true)}>
              Show controls
            </WarmButton>
          </div>
        </div>
      </WarmPage>
    );
  }

  const thread = (
    <>
      {demo ? (
        <>
          <div className="br-ub">{DEMO_BROWSER_THREAD.ask}</div>
          <div className="br-m">
            <CastTile role={DEMO_BROWSER_THREAD.role} size={30} radius={9} />
            <div>
              <div className="br-wh">
                {info.driver === "You" ? (agentDriver.current ?? "Scout") : (info.driver ?? "Scout")}
                <span>{DEMO_BROWSER_THREAD.who}</span>
              </div>
              <p className="br-tx">
                <Bolded text={DEMO_BROWSER_THREAD.reply} />
              </p>
              <div className="br-steps" role="list" aria-label="Steps">
                {DEMO_BROWSER_THREAD.steps.map((s) => (
                  <div key={s.text} role="listitem" className="br-step">
                    <span className={cn("wk-cbx", s.state === "done" && "on", s.state === "now" && "now")} aria-hidden="true">
                      {s.state === "done" && <Icon name="check" className="h-2.5 w-2.5" />}
                    </span>
                    <span className={s.state === "needs" ? "wk-mt" : undefined}>{s.text}</span>
                    {s.state === "now" && <em className="wk-xs wk-ft">now</em>}
                    {s.state === "needs" && (
                      <em className="br-tag">
                        <i aria-hidden="true" />
                        needs you
                      </em>
                    )}
                  </div>
                ))}
              </div>
            </div>
          </div>
          {turnOpen && !isMine && (
            <div className="br-turn" data-testid="browser-your-turn">
              <span className="br-tag">
                <i aria-hidden="true" />
                {DEMO_BROWSER_THREAD.turn.tag}
              </span>
              <div className="br-turn-t">{DEMO_BROWSER_THREAD.turn.title}</div>
              <p className="wk-sm wk-mt mt-0.5">{DEMO_BROWSER_THREAD.turn.body}</p>
              <div className="br-turn-a">
                <WarmButton
                  size="sm"
                  tone="sun"
                  icon={<Icon name="pointer-click" aria-hidden="true" className="h-3.5 w-3.5" />}
                  onClick={takeOver}
                >
                  Take over
                </WarmButton>
                <WarmButton size="sm" onClick={() => setTurnOpen(false)}>
                  Not now
                </WarmButton>
              </div>
            </div>
          )}
        </>
      ) : (
        <>
          <div className="br-m">
            {driverName ? <CastTile role={role} size={30} radius={9} /> : <Icon name="globe" className="h-5 w-5" />}
            <div>
              <div className="br-wh">
                {statusCopy}
                {info.task ? <span>Task {info.task}</span> : null}
              </div>
              <p className="br-tx wk-mt">{info.title || info.url || "Nothing open yet"}</p>
            </div>
          </div>
          {needsYou && turnOpen && (
            <div className="br-turn" data-testid="browser-your-turn">
              <span className="br-tag">
                <i aria-hidden="true" />
                Your turn
              </span>
              <div className="br-turn-t">{info.handoff || `${driverName ?? "Your teammate"} needs you on this page.`}</div>
              <p className="wk-sm wk-mt mt-0.5">
                Take over to do it. {driverName ?? "Your teammate"} waits, then picks up right where you left off.
              </p>
              <div className="br-turn-a">
                <WarmButton
                  size="sm"
                  tone="sun"
                  icon={<Icon name="pointer-click" aria-hidden="true" className="h-3.5 w-3.5" />}
                  onClick={takeOver}
                >
                  Take over
                </WarmButton>
                <WarmButton size="sm" onClick={() => setTurnOpen(false)}>
                  Not now
                </WarmButton>
              </div>
            </div>
          )}
          {isMine && (
            <div className="br-turn">
              <div className="br-turn-t">You’re driving</div>
              <p className="wk-sm wk-mt mt-0.5">
                {info.handoff ? `Ask: ${info.handoff}. ` : ""}Give back when you’re done ({"⌘"}Esc), and your teammate picks up from here.
              </p>
            </div>
          )}
        </>
      )}
      {info.fileRequest && (
        <div className="br-turn" data-testid="browser-file-request">
          <span className="br-tag">
            <i aria-hidden="true" />
            The page wants a file
          </span>
          <input
            ref={fileInputRef}
            type="file"
            className="hidden"
            onChange={(e) => {
              const file = e.target.files?.[0];
              if (file) handleFileUpload(file).catch(() => undefined);
            }}
          />
          <div className="br-turn-a">
            <WarmButton size="sm" onClick={() => fileInputRef.current?.click()}>
              Choose…
            </WarmButton>
          </div>
        </div>
      )}
      {problem && (
        <div className="br-problem" role="alert">
          <Icon name="triangle-alert" aria-hidden="true" className="h-3.5 w-3.5" />
          <span>{problem}</span>
        </div>
      )}
      <form
        className="br-box"
        onSubmit={(e) => {
          e.preventDefault();
          sendReply();
        }}
      >
        <textarea
          rows={1}
          aria-label={`Reply to ${driverName ?? "your teammate"}`}
          placeholder={`Reply to ${driverName ?? "your teammate"}…`}
          value={reply}
          onChange={(e) => setReply(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              sendReply();
            }
          }}
        />
        <div className="br-bx">
          <button type="button" className="br-ib" aria-label="Attach" disabled>
            <Icon name="plus" aria-hidden="true" className="h-4 w-4" />
          </button>
          <button type="submit" className="br-ib br-snd" aria-label="Send reply" disabled={!reply.trim()}>
            <Icon name="arrow-up" aria-hidden="true" className="h-4 w-4" />
          </button>
        </div>
      </form>
    </>
  );

  const context = (
    <div className="flex flex-col gap-4" data-testid="browser-context">
      <section>
        <WarmLabel>This page</WarmLabel>
        <div className="mt-2">
          <div className="br-ctx-row">
            <Icon name={secure ? "lock" : "globe"} aria-hidden="true" className="h-3.5 w-3.5" />
            <span className="min-w-0 flex-1 truncate">{info.title || "Untitled"}</span>
          </div>
          <div className="br-ctx-row wk-ft">
            <span className="min-w-0 flex-1 truncate font-mono text-micro">{info.url || "about:blank"}</span>
          </div>
        </div>
      </section>
      <section aria-label="Browser tabs">
        <WarmLabel>Tabs</WarmLabel>
        <div className="mt-2">
          {tabs.map((t) => (
            <div key={t.id} className="br-ctx-row">
              <button
                type="button"
                className={cn("min-w-0 flex-1 truncate text-left", t.active && "font-semibold")}
                disabled={!isMine}
                aria-current={t.active ? "page" : undefined}
                onClick={() => {
                  sendInput({ kind: "tab", id: t.id }).catch(() => undefined);
                }}
              >
                {t.title || t.url}
              </button>
              {isMine && tabs.length > 1 && (
                <button
                  type="button"
                  className="br-ib"
                  aria-label={`Close ${t.title || "tab"}`}
                  onClick={() => {
                    sendInput({ kind: "closetab", id: t.id }).catch(() => undefined);
                  }}
                >
                  <Icon name="x" aria-hidden="true" className="h-3.5 w-3.5" />
                </button>
              )}
            </div>
          ))}
          <div className="br-ctx-row">
            <WarmButton
              size="sm"
              tone="quiet"
              disabled={!isMine}
              icon={<Icon name="plus" aria-hidden="true" className="h-3.5 w-3.5" />}
              onClick={() => {
                sendInput({ kind: "newtab" }).catch(() => undefined);
              }}
            >
              New tab
            </WarmButton>
          </div>
        </div>
      </section>
      <section aria-label="Browser options">
        <WarmLabel>Options</WarmLabel>
        <div className="mt-2">
          <div className="br-ctx-row">
            <span className="flex-1">Show Chrome controls</span>
            <WarmSwitch
              label="Show Chrome controls"
              checked={Boolean(info.chromeUI)}
              disabled={!isMine}
              onChange={(show) => {
                sendInput({ kind: "chrome", show }).catch(() => undefined);
              }}
            />
          </div>
          <div className="br-ctx-row">
            <span className="flex-1">Open the live view in your browser</span>
            <WarmButton
              size="sm"
              disabled={!secureSessionUrl && !session?.url}
              icon={<Icon name="external-link" aria-hidden="true" className="h-3.5 w-3.5" />}
              onClick={() => {
                const target = secureSessionUrl ?? session?.url;
                if (target)
                  getDesktopBridge()
                    .shell.openExternal(target)
                    .catch(() => undefined);
              }}
            >
              Open
            </WarmButton>
          </div>
        </div>
      </section>
    </div>
  );

  return (
    <WarmPage testId="browser-page" look="w5.3">
      {header}
      <div className="br-body">
        {!wide && <div className="br-thread">{tab === "thread" ? thread : context}</div>}
        <div className="br-stage">
          <section className="br-live" aria-label="Live browser" data-testid="browser-live">
            <div className="br-bar">
              <span className="br-livetag">
                <i className={cn("wk-dot", info.connected && !paused && "ok")} aria-hidden="true" />
                {paused ? "Paused" : info.connected || isPreview ? "Live" : "Offline"}
              </span>
              {isMine ? (
                <span className="flex items-center">
                  <button
                    type="button"
                    className="br-ib"
                    aria-label="Back"
                    onClick={() => {
                      sendInput({ kind: "back" }).catch(() => undefined);
                    }}
                  >
                    <Icon name="arrow-left" aria-hidden="true" className="h-3.5 w-3.5" />
                  </button>
                  <button
                    type="button"
                    className="br-ib"
                    aria-label="Forward"
                    onClick={() => {
                      sendInput({ kind: "forward" }).catch(() => undefined);
                    }}
                  >
                    <Icon name="arrow-right" aria-hidden="true" className="h-3.5 w-3.5" />
                  </button>
                  <button
                    type="button"
                    className="br-ib"
                    aria-label="Reload"
                    onClick={() => {
                      sendInput({ kind: "reload" }).catch(() => undefined);
                    }}
                  >
                    <Icon name="refresh" aria-hidden="true" className="h-3.5 w-3.5" />
                  </button>
                </span>
              ) : (
                driverName && <CastTile role={role} size={22} radius={7} />
              )}
              <form
                className="br-url"
                onSubmit={(e) => {
                  e.preventDefault();
                  if (isMine && (urlInput ?? "").trim()) {
                    sendInput({ kind: "go", url: (urlInput ?? "").trim() }).catch(() => undefined);
                  }
                }}
              >
                <Icon name={secure ? "lock" : "globe"} aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />
                {isMine ? (
                  <input
                    aria-label="Browser address bar"
                    value={addressFocused ? urlInput : info.url}
                    onFocus={() => {
                      setAddressFocused(true);
                      setUrlInput(info.url === "about:blank" ? "" : info.url);
                    }}
                    onBlur={() => setAddressFocused(false)}
                    onChange={(e) => setUrlInput(e.target.value)}
                    placeholder="Search or enter website"
                  />
                ) : (
                  <>
                    <span className="host">{host || "about:blank"}</span>
                    <span className="path">{path}</span>
                  </>
                )}
              </form>
              {demo && !isMine && (
                <WarmButton
                  size="sm"
                  aria-pressed={paused}
                  icon={<Icon name={paused ? "play" : "pause"} aria-hidden="true" className="h-3.5 w-3.5" />}
                  onClick={() => setPaused((p) => !p)}
                >
                  {paused ? "Resume" : "Pause"}
                </WarmButton>
              )}
              {isMine ? (
                <WarmButton
                  size="sm"
                  tone="ink"
                  data-testid="browser-handback-btn"
                  icon={<Icon name="undo" aria-hidden="true" className="h-3.5 w-3.5" />}
                  onClick={giveBack}
                >
                  Give back
                </WarmButton>
              ) : (
                <WarmButton
                  size="sm"
                  data-testid="browser-takeover-btn"
                  icon={<Icon name="pointer-click" aria-hidden="true" className="h-3.5 w-3.5" />}
                  onClick={takeOver}
                >
                  Take over
                </WarmButton>
              )}
              <button
                type="button"
                className="br-ib"
                aria-label={wide ? "Show the thread" : "Expand the live view"}
                aria-pressed={wide}
                onClick={() => setWide((w) => !w)}
              >
                <Icon name={wide ? "minimize" : "maximize"} aria-hidden="true" className="h-3.5 w-3.5" />
              </button>
            </div>

            <div className="br-view" onClick={handleViewportClick} onWheel={handleViewportWheel}>
              {demo ? (
                <Suspense fallback={null}>
                  <LazyBrowserDemoPage />
                </Suspense>
              ) : secureSessionUrl ? (
                <iframe title="Live Remote Browser" src={secureSessionUrl} />
              ) : frameUrl ? (
                <img src={frameUrl} alt="Remote browser frame" />
              ) : (
                <div className="br-empty">
                  <Icon name="globe" className="h-8 w-8 text-[var(--eh-text)]" />
                  <div className="text-body font-semibold text-[var(--eh-text)]">{info.title}</div>
                  <p className="wk-xs wk-mt max-w-[460px]">
                    {!info.connected && !isPreview
                      ? "No live browser right now. Start a browser task, or Take over to open one."
                      : isMine
                        ? "You have the browser. Use the address bar and the back, forward and reload buttons above."
                        : "The live page shows here as soon as the stream connects."}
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
              )}

              {/* Input forwarding in preview only (live sessions stream over WebRTC). */}
              {isPreview && isMine && !demo && (
                <div onClick={(e) => e.stopPropagation()} className="br-fwd">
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

            <div className="br-foot" data-testid="browser-status">
              <span className="who">
                {!isMine && driverName && <CastTile role={role} size={20} radius={6} />}
                <b>{paused ? `${driverName ?? "Your teammate"} is paused` : statusCopy}</b>
              </span>
              <span className="wk-xs wk-mt what">
                {demo && !isMine ? DEMO_BROWSER_THREAD.footer.step : isMine ? "Give back when done · ⌘Esc" : info.title}
              </span>
              <span className="wk-fl flex-1" />
              {lastForwardedInput && isMine && (
                <span className="wk-xs wk-ft flex items-center gap-1">
                  <Icon name="pointer-click" aria-hidden="true" className="h-3 w-3" />
                  {lastForwardedInput}
                </span>
              )}
              {demo && !isMine && (
                <span className="br-tag">
                  <i aria-hidden="true" />
                  {DEMO_BROWSER_THREAD.footer.next}
                </span>
              )}
              {!demo && needsYou && (
                <span className="br-tag">
                  <i aria-hidden="true" />
                  Needs you
                </span>
              )}
            </div>
          </section>
        </div>
      </div>
    </WarmPage>
  );
}
