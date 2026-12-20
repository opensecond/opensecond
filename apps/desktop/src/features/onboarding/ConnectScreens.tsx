import { useEffect, useState, type ReactNode } from "react";
import { cloudAccountApi } from "@/api/account.ts";
import { Button, Checkbox, Icon, Input, cn } from "@/design-system/index.ts";
import { AppleMark, GitHubMark, GoogleMark } from "@/features/account/AccountSignInPanel.tsx";
import { groupByHome } from "@/features/account/accountComputers.tsx";
import { useOpenHome } from "@/features/account/useOpenHome.tsx";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { AccountAuthState, AccountLinkedMachine, AccountSignInProvider, HutKeepLit, SessionTokens } from "@/shared/ipc.ts";

/** The account's sign-in state, live. */
export function useAccountAuth(): AccountAuthState | null {
  const [auth, setAuth] = useState<AccountAuthState | null>(null);
  useEffect(() => {
    let live = true;
    const unsub = cloudAccountApi.onChange((next) => live && setAuth(next));
    cloudAccountApi
      .getStatus()
      .then((s) => {
        if (!live) return;
        setAuth((prev) => prev ?? s);
        if (s.phase === "signed_in" && s.machines === null) cloudAccountApi.listMachines().catch(() => undefined);
      })
      .catch(() => undefined);
    return () => {
      live = false;
      unsub();
    };
  }, []);
  return auth;
}

/** Canvas 1b–1d: text on the left, the card on the right. */
function ConnectLayout({
  title,
  text,
  art,
  testId,
  children,
}: {
  title: ReactNode;
  text: string;
  art?: ReactNode;
  testId: string;
  children: ReactNode;
}) {
  return (
    <div data-testid={testId} className="grid items-start gap-16 lg:grid-cols-[1fr_480px]">
      <section>
        <p className="mb-3.5 text-caption font-semibold tracking-[0.08em] text-[var(--eh-text-faint)] uppercase">Step 1 · Connect</p>
        <h1 className="text-hero font-semibold tracking-[-0.03em]">{title}</h1>
        <p className="mt-3 max-w-[420px] text-body text-[var(--eh-text-faint)]">{text}</p>
        {art}
      </section>
      {children}
    </div>
  );
}

const CARD = "rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)]";
const TILE =
  "grid h-9 w-9 shrink-0 place-items-center rounded-[var(--eh-radius-sm)] bg-[var(--eh-surface-raised)] text-[var(--eh-text-muted)]";

function RouteRow({
  order,
  icon,
  title,
  detail,
  action,
}: {
  order: string;
  icon: ReactNode;
  title: string;
  detail: string;
  action?: ReactNode;
}) {
  return (
    <div className="flex items-center gap-3.5 border-t border-[var(--eh-border-subtle)] px-[18px] py-4">
      <span className="w-3 font-mono text-micro text-[var(--eh-text-faint)]">{order}</span>
      <span className={TILE}>{icon}</span>
      <div className="min-w-0 flex-1">
        <div className="text-body font-medium">{title}</div>
        <div className="mt-[3px] text-caption text-[var(--eh-text-faint)]">{detail}</div>
      </div>
      {action}
    </div>
  );
}

function LinkArt() {
  return (
    <svg viewBox="0 0 400 120" width="400" height="120" fill="none" stroke="currentColor" className="mt-11 max-w-full" aria-hidden="true">
      <rect x="1" y="30" width="96" height="62" rx="8" strokeOpacity=".4" />
      <path d="M30 104h38" strokeOpacity=".4" />
      <text x="49" y="66" textAnchor="middle" fill="currentColor" stroke="none" fontSize="11" opacity=".6">
        This computer
      </text>
      <rect x="303" y="30" width="96" height="62" rx="8" strokeOpacity=".4" />
      <path d="M332 104h38" strokeOpacity=".4" />
      <text x="351" y="66" textAnchor="middle" fill="currentColor" stroke="none" fontSize="11" opacity=".6">
        Your server
      </text>
      <path d="M98 54H302M98 68H302" strokeOpacity=".15" strokeDasharray="3 5" />
      <circle cx="200" cy="61" r="18" fill="var(--eh-bg)" strokeOpacity=".35" />
      <rect x="193" y="60" width="14" height="10" rx="2" strokeOpacity=".8" />
      <path d="M196 60v-3a4 4 0 0 1 8 0v3" strokeOpacity=".8" />
      <circle cx="140" cy="54" r="2.5" fill="currentColor" stroke="none" />
      <circle cx="262" cy="68" r="2.5" fill="currentColor" stroke="none" opacity=".5" />
    </svg>
  );
}

export interface PairForm {
  url: string;
  code: string;
  busy: boolean;
  setUrl: (v: string) => void;
  setCode: (v: string) => void;
  submit: () => void;
}

/** 1b · Two ways in: sign in to the account, or pair with a code. */
export function ConnectChoose({ onSignIn, pair }: { onSignIn: () => void; pair: PairForm }) {
  return (
    <ConnectLayout
      testId="onboarding-step-connect"
      title={
        <>
          Connect to your
          <br />
          OpenSecond server
        </>
      }
      text="Your chats, tasks and AI stay on the other computer. This one becomes a window onto it."
      art={<LinkArt />}
    >
      <section className={cn(CARD, "overflow-hidden")}>
        <div className="px-[18px] pt-[18px] pb-3.5 text-body font-semibold">Two ways in</div>
        <RouteRow
          order="1"
          icon={<Icon name="user" className="h-[18px] w-[18px]" />}
          title="Sign in to your account"
          detail="Your OpenSecond servers show up, pick one"
          action={
            <Button variant="secondary" size="lg" data-testid="onboarding-sign-in" onClick={onSignIn}>
              Sign in
            </Button>
          }
        />
        <RouteRow
          order="2"
          icon={<Icon name="link" className="h-[18px] w-[18px]" />}
          title="Pair with a code"
          detail="On the other computer: Settings › Devices"
        />
        <div data-testid="onboarding-pair-panel" className="flex flex-col gap-3 pr-[18px] pb-5 pl-[94px]">
          <Input
            label="Server address"
            monospace
            value={pair.url}
            onChange={(e) => pair.setUrl(e.target.value)}
            placeholder="https://studio-mini.local:7420"
          />
          <Input label="Pairing code" monospace value={pair.code} onChange={(e) => pair.setCode(e.target.value)} placeholder="PAIR-2048" />
          <Button
            variant="primary"
            size="lg"
            data-testid="onboarding-pair-connect"
            loading={pair.busy}
            disabled={!pair.url.trim() || !pair.code.trim()}
            iconRight={<Icon name="arrow-right" className="ob-arrow h-[15px] w-[15px]" />}
            onClick={pair.submit}
          >
            Connect
          </Button>
        </div>
      </section>
    </ConnectLayout>
  );
}

const PROVIDERS: { id: AccountSignInProvider; label: string; mark: ReactNode }[] = [
  { id: "apple", label: "Continue with Apple", mark: <AppleMark /> },
  { id: "google", label: "Continue with Google", mark: <GoogleMark /> },
  { id: "github", label: "Continue with GitHub", mark: <GitHubMark /> },
  { id: "email", label: "Continue with email", mark: <Icon name="mail" className="h-[17px] w-[17px]" /> },
];

const PROVIDER_BUTTON =
  "flex h-11 w-full items-center justify-center gap-2.5 rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] text-list font-semibold transition-colors hover:border-[var(--eh-border-heavy)]";

/** 1c · Sign in in the browser, or with a short code on another device. */
export function ConnectSignIn({
  auth,
  onPick,
  onCode,
}: {
  auth: AccountAuthState | null;
  onPick: (p: AccountSignInProvider) => void;
  onCode: () => void;
}) {
  const flow = auth?.phase === "signing_in" ? auth.signIn : null;
  return (
    <ConnectLayout
      testId="onboarding-step-sign-in"
      title={
        <>
          Sign in to find
          <br />
          your server
        </>
      }
      text="Use the same account you used on the computer that runs OpenSecond. Your account only lists your computers. Your chats stay sealed between your devices."
    >
      <section className={cn(CARD, "p-[22px]")}>
        <div className="text-body font-semibold">Sign in or create an account</div>
        <div className="mt-1 text-caption text-[var(--eh-text-faint)]">Opens in your browser. OpenSecond never sees your password.</div>
        <div className="mt-[18px] flex flex-col gap-2.5">
          {PROVIDERS.map((p) => (
            <button key={p.id} type="button" data-testid={`cloud-signin-${p.id}`} className={PROVIDER_BUTTON} onClick={() => onPick(p.id)}>
              {p.mark}
              {p.label}
            </button>
          ))}
        </div>
        {auth?.error && (
          <p role="status" data-testid="cloud-signin-error" className="mt-3 text-caption text-[var(--eh-danger-text)]">
            {auth.error}
          </p>
        )}
        <div className="mt-5 border-t border-[var(--eh-border-subtle)] pt-4">
          {flow?.kind === "device_code" ? (
            <div data-testid="onboarding-device-code">
              <div className="text-list font-medium">Enter this code on your phone or any computer</div>
              <code className="mt-2 block font-mono text-card-title font-semibold tracking-[0.1em]">{flow.userCode}</code>
              {flow.pageUrl && <div className="mt-1 text-caption text-[var(--eh-text-faint)]">{flow.pageUrl}</div>}
            </div>
          ) : (
            <>
              <div className="text-list font-medium">No browser here?</div>
              <div className="mt-[3px] text-caption text-[var(--eh-text-faint)]">
                Get a short code, then enter it on your phone or any computer.
              </div>
              <div className="mt-2.5 flex">
                <Button variant="secondary" size="lg" data-testid="cloud-signin-device" onClick={onCode}>
                  Sign in with a code
                </Button>
              </div>
            </>
          )}
        </div>
      </section>
    </ConnectLayout>
  );
}

/** The footer note on 1c while a browser sign-in waits. */
export function BrowserWaitNote({ auth }: { auth: AccountAuthState | null }) {
  const url = auth?.phase === "signing_in" && auth.signIn?.kind === "pkce_window" ? auth.signIn.pageUrl : undefined;
  if (!url) return null;
  return (
    <span>
      Waiting for your browser?{" "}
      <button
        type="button"
        className="underline"
        onClick={() => {
          getDesktopBridge()
            .shell.openExternal(url)
            .catch(() => undefined);
        }}
      >
        Open it again
      </button>
    </span>
  );
}

function ServerCard({
  home,
  workers,
  primary,
  opening,
  onOpen,
}: {
  home: AccountLinkedMachine;
  workers: AccountLinkedMachine[];
  primary: boolean;
  opening: boolean;
  onOpen?: () => void;
}) {
  return (
    <div data-testid={`onboarding-server-${home.id}`} className={cn(CARD, "overflow-hidden", primary && "border-[var(--eh-border-heavy)]")}>
      <div className="grid grid-cols-[40px_1fr_auto] items-center gap-3.5 py-4 pr-4 pl-[18px]">
        <span className="relative grid h-10 w-10 place-items-center rounded-[10px] bg-[var(--eh-surface-raised)] text-[var(--eh-text-muted)]">
          <Icon name="server" className="h-5 w-5" />
          <i
            className={cn(
              "absolute -right-0.5 -bottom-0.5 h-2.5 w-2.5 rounded-full border-2 border-[var(--eh-card-bg)]",
              home.connected ? "bg-[var(--eh-success)]" : "bg-[var(--eh-text-faint)]",
            )}
          />
        </span>
        <div>
          <b className="block text-body font-semibold">{home.name}</b>
          <small className="text-caption text-[var(--eh-text-faint)]">{home.connected ? "Online" : lastSeen(home.lastSeen)}</small>
        </div>
        <Button variant={primary ? "primary" : "secondary"} size="lg" loading={opening} disabled={!onOpen} onClick={onOpen}>
          Open
        </Button>
      </div>
      <div className="flex flex-wrap items-center gap-2 border-t border-[var(--eh-border-subtle)] py-3 pr-[18px] pl-[72px] text-caption">
        <span className="mr-1 text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">Workers</span>
        {workers.length === 0 ? (
          <span className="text-[var(--eh-text-faint)]">None yet</span>
        ) : (
          workers.map((w) => (
            <span
              key={w.id}
              className="inline-flex h-[26px] items-center gap-1.5 rounded-full border border-[var(--eh-border)] px-2.5 text-[var(--eh-text-muted)]"
            >
              <span className={cn("h-1.5 w-1.5 rounded-full", w.connected ? "bg-[var(--eh-success)]" : "bg-[var(--eh-text-faint)]")} />
              <Icon name="laptop" className="h-[13px] w-[13px]" />
              {w.name}
            </span>
          ))
        )}
      </div>
    </div>
  );
}

function lastSeen(ms: number | null): string {
  if (!ms) return "Not seen yet";
  const days = Math.floor((Date.now() - ms) / 86_400_000);
  if (days >= 1) return `Last seen ${days} ${days === 1 ? "day" : "days"} ago`;
  const hours = Math.floor((Date.now() - ms) / 3_600_000);
  return hours >= 1 ? `Last seen ${hours} ${hours === 1 ? "hour" : "hours"} ago` : "Last seen just now";
}

/** Sample servers for the preview, as drawn on the canvas. */
export const PREVIEW_SERVERS: AccountLinkedMachine[] = [
  { id: "studio", publicKey: "", name: "Studio Mini", relayUrl: "", connected: true, lastSeen: Date.now(), linkedAt: 0, role: "home" },
  {
    id: "mbp",
    publicKey: "",
    name: "Your MacBook",
    relayUrl: "",
    connected: true,
    lastSeen: Date.now(),
    linkedAt: 0,
    role: "device",
    homeMachineId: "studio",
  },
  {
    id: "imac",
    publicKey: "",
    name: "Office iMac",
    relayUrl: "",
    connected: false,
    lastSeen: null,
    linkedAt: 0,
    role: "device",
    homeMachineId: "studio",
  },
  {
    id: "office",
    publicKey: "",
    name: "Office PC",
    relayUrl: "",
    connected: false,
    lastSeen: Date.now() - 3 * 86_400_000,
    linkedAt: 0,
    role: "home",
  },
];

/** 1d · The account's servers, each with its workers. Open one and this computer becomes its window. */
export function ConnectServers({
  email,
  provider,
  machines,
  initialKeep,
  onSwitch,
  onOpened,
  onOpenPreview,
  onSetupHere,
  onPairWithCode,
}: {
  email: string;
  provider?: AccountSignInProvider;
  /** `null` while the list loads. Preview passes sample servers and no `onOpened`. */
  machines: AccountLinkedMachine[] | null;
  initialKeep?: HutKeepLit;
  onSwitch: () => void;
  onOpened?: (session: SessionTokens) => void | Promise<void>;
  /** Preview only: Open goes straight into the sample workspace. */
  onOpenPreview?: () => void;
  /** Zero servers linked yet: set up OpenSecond on this computer with chosen background options. */
  onSetupHere?: (keep: HutKeepLit) => void;
  /** Zero servers linked yet: return to code pairing instead of waiting for auto-discovery. */
  onPairWithCode?: () => void;
}) {
  const opener = useOpenHome(onOpened ?? (() => undefined));
  const { homes } = groupByHome(machines ?? []);
  const sorted = [...homes].sort((a, b) => +b.home.connected - +a.home.connected);
  const mark = PROVIDERS.find((p) => p.id === provider)?.mark;
  const noServers = machines !== null && sorted.length === 0;

  const [whenClosed, setWhenClosed] = useState(initialKeep?.whenClosed ?? true);
  const [atLogin, setAtLogin] = useState(initialKeep?.atLogin ?? true);
  const [waiting, setWaiting] = useState(false);

  useEffect(() => {
    if (!waiting || !noServers) return undefined;
    const id = window.setInterval(() => {
      cloudAccountApi.listMachines().catch(() => undefined);
    }, 4_000);
    return () => window.clearInterval(id);
  }, [waiting, noServers]);

  useEffect(() => {
    if (!noServers) setWaiting(false);
  }, [noServers]);

  const accountRow = (
    <div className="flex items-center gap-2.5 px-1 pb-1">
      {mark}
      <span className="text-list text-[var(--eh-text-muted)]">
        Signed in as <b className="text-[var(--eh-text)]">{email}</b>
      </span>
      <button
        type="button"
        data-testid="onboarding-switch-account"
        className="ml-auto text-caption text-[var(--eh-text-muted)] underline"
        onClick={onSwitch}
      >
        Switch
      </button>
    </div>
  );

  if (noServers) {
    return (
      <ConnectLayout
        testId="onboarding-step-servers"
        title="Where should OpenSecond live?"
        text="No servers are linked to this account yet. Set up OpenSecond on this computer, or wait while you connect one that's already running."
      >
        <section className="flex flex-col gap-3">
          {accountRow}
          <div data-testid="onboarding-live-here" className={cn(CARD, "overflow-hidden border-[var(--eh-border-heavy)]")}>
            <div className="flex items-start gap-3.5 px-[18px] py-4">
              <span className={TILE}>
                <Icon name="laptop" className="h-5 w-5" />
              </span>
              <div className="min-w-0 flex-1">
                <div className="text-body font-semibold">On this computer</div>
                <div className="mt-0.5 text-caption text-[var(--eh-text-faint)]">
                  Your chats, memory and keys stay private on this computer.
                </div>
              </div>
            </div>
            <div className="flex flex-col gap-3 border-t border-[var(--eh-border-subtle)] px-[18px] py-3.5">
              <Checkbox
                data-testid="onboarding-keep-when-closed"
                checked={whenClosed}
                onCheckedChange={setWhenClosed}
                label="Keep running when closed"
                description="Keep your assistant working in the background after closing the window"
              />
              <Checkbox
                data-testid="onboarding-keep-at-login"
                checked={atLogin}
                onCheckedChange={setAtLogin}
                label="Start at login"
                description="Start automatically when you sign in to this computer"
              />
            </div>
            <div className="flex items-center justify-end border-t border-[var(--eh-border-subtle)] px-[18px] py-3.5">
              <Button
                variant="primary"
                size="lg"
                data-testid="onboarding-setup-here"
                iconRight={<Icon name="arrow-right" className="ob-arrow h-[15px] w-[15px]" />}
                onClick={() => onSetupHere?.({ whenClosed, atLogin })}
              >
                Set up here
              </Button>
            </div>
          </div>

          <div data-testid="onboarding-live-elsewhere" className={cn(CARD, "overflow-hidden")}>
            <div className="flex items-start gap-3.5 px-[18px] py-4">
              <span className={TILE}>
                <Icon name="server" className="h-5 w-5" />
              </span>
              <div className="min-w-0 flex-1">
                <div className="text-body font-semibold">It&apos;s already on another computer</div>
                <div className="mt-0.5 text-caption text-[var(--eh-text-faint)]">
                  On that computer, open Settings › Devices and sign in to this account. It will appear here automatically.
                </div>
              </div>
            </div>
            <div className="flex flex-wrap items-center justify-between gap-2.5 border-t border-[var(--eh-border-subtle)] px-[18px] py-3.5">
              {!waiting ? (
                <>
                  {onPairWithCode && (
                    <Button variant="ghost" size="md" data-testid="onboarding-pair-instead" onClick={onPairWithCode}>
                      Pair with a code
                    </Button>
                  )}
                  <Button
                    variant="secondary"
                    size="lg"
                    className="ml-auto"
                    data-testid="onboarding-wait-for-server"
                    onClick={() => {
                      setWaiting(true);
                      cloudAccountApi.listMachines().catch(() => undefined);
                    }}
                  >
                    Wait for it
                  </Button>
                </>
              ) : (
                <>
                  <span
                    data-testid="onboarding-waiting-status"
                    className="flex items-center gap-2 text-caption text-[var(--eh-text-muted)]"
                  >
                    <Icon name="loader" className="h-3.5 w-3.5 animate-spin text-[var(--eh-text-muted)]" />
                    Waiting for your server…
                  </span>
                  <div className="ml-auto flex items-center gap-2">
                    <Button
                      variant="secondary"
                      size="md"
                      data-testid="onboarding-refresh-servers"
                      onClick={() => {
                        cloudAccountApi.listMachines().catch(() => undefined);
                      }}
                    >
                      Check now
                    </Button>
                    {onPairWithCode && (
                      <Button variant="ghost" size="md" data-testid="onboarding-pair-instead" onClick={onPairWithCode}>
                        Pair with a code
                      </Button>
                    )}
                  </div>
                </>
              )}
            </div>
          </div>
        </section>
        {opener.dialog}
      </ConnectLayout>
    );
  }

  return (
    <ConnectLayout
      testId="onboarding-step-servers"
      title="Pick your server"
      text="Your server keeps your chats and tasks. Workers are extra computers that do jobs for it. Open the server, and this computer becomes a window onto it."
    >
      <section className="flex flex-col gap-3">
        {accountRow}
        {machines === null ? (
          <div className="px-1 text-caption text-[var(--eh-text-faint)]">Finding your servers…</div>
        ) : (
          sorted.map((g, i) => (
            <ServerCard
              key={g.home.id}
              home={g.home}
              workers={g.devices}
              primary={i === 0 && g.home.connected}
              opening={opener.openingId === g.home.id}
              onOpen={onOpened ? () => opener.open(g.home) : onOpenPreview}
            />
          ))
        )}
        <p className="px-1 pt-1 text-caption text-[var(--eh-text-faint)]">
          Don't see it? On that computer, open Settings › Devices and press <b className="text-[var(--eh-text-muted)]">Add this computer</b>
          .
        </p>
      </section>
      {opener.dialog}
    </ConnectLayout>
  );
}
