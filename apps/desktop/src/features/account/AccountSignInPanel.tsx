import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { cloudAccountApi, isLoopbackServerUrl, linkLocalHutToAccount } from "@/api/account.ts";
import type { OpenSecondApiClient } from "@/api/client.ts";
import {
  Badge,
  Button,
  Card,
  CardBody,
  Dialog,
  GOOGLE_MARK_COLORS,
  Input,
  Select,
  cn,
  useTheme,
  useToast,
  Icon,
} from "@/design-system/index.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { ComputerList } from "@/features/account/accountComputers.tsx";
import { useOpenHome } from "@/features/account/useOpenHome.tsx";
import type { AccountAuthState, AccountProviderConfig, AccountSignInProvider, SessionTokens } from "@/shared/ipc.ts";
import { useOptionalWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export interface AccountSignInPanelProps {
  /** `devices`: only the account's computers, for Settings › Devices (nothing while signed out). */
  variant?: "settings" | "connect" | "onboarding" | "devices";
  activeServerUrl?: string | null;
  getClient?: () => OpenSecondApiClient | null;
  /** Opens a Home's session (Open on a Home row); without it, the workspace connects to it and shows its chats. */
  onOpenSession?: (session: SessionTokens) => void | Promise<void>;
  onAuthChange?: (state: AccountAuthState) => void;
  onSkip?: () => void;
  /**
   * `stack`: a calm single column for onboarding — no card header or Provider toggle, uniform full-width sign-in
   * buttons, and device-code sign-in in one quiet link row with `links`.
   */
  layout?: "card" | "stack";
  /** Extra quiet links for the stack layout's link row (e.g. Pair with a code). */
  links?: ReactNode;
}

// The Provider form's starting values, for an app built without account settings. A build that has them (or a
// whole OPENSECOND_ACCOUNT_* set in the app's environment) reports a defaultConfig, which replaces these.
const DEFAULT_CUSTOM_CONFIG: AccountProviderConfig = {
  issuer: "https://clerk.opensecond.ai",
  clientId: "",
  directoryUrl: "https://relay.opensecond.ai",
  relayDomain: "relay.opensecond.ai",
};

const PROVIDER_LABELS: Record<AccountSignInProvider, string> = {
  apple: "Apple",
  google: "Google",
  github: "GitHub",
  email: "Email",
};

export function AppleMark() {
  return (
    <svg viewBox="0 0 16 14" className="h-3.5 w-3.5 shrink-0" aria-hidden="true">
      <path
        fill="currentColor"
        d="M12.15 6.39c-.02 1.98 1.74 2.95 1.82 2.99-.02.05-.28.97-.94 1.92-.56.82-1.15 1.64-2.07 1.66-.9.02-1.2-.53-2.23-.53-1.03 0-1.36.52-2.22.55-.89.03-1.57-.89-2.14-1.71-1.16-1.68-2.05-4.74-.86-6.81.59-1.03 1.65-1.68 2.8-1.7.87-.02 1.7.59 2.23.59.53 0 1.54-.73 2.6-.62.44.02 1.69.18 2.49 1.35-.06.04-1.48.87-1.48 2.31zm-1.71-4.53c.47-.57.79-1.37.7-2.16-.68.03-1.5.45-1.99 1.02-.43.5-.82 1.32-.71 2.1.76.06 1.53-.39 2-.96z"
      />
    </svg>
  );
}

export function GoogleMark() {
  return (
    <svg viewBox="0 0 18 18" className="h-3.5 w-3.5 shrink-0" aria-hidden="true">
      <path
        fill={GOOGLE_MARK_COLORS.blue}
        d="M17.64 9.2c0-.64-.06-1.25-.16-1.84H9v3.48h4.84a4.14 4.14 0 0 1-1.8 2.72v2.26h2.92c1.7-1.57 2.68-3.88 2.68-6.62z"
      />
      <path
        fill={GOOGLE_MARK_COLORS.green}
        d="M9 18c2.43 0 4.47-.8 5.96-2.18l-2.92-2.26c-.8.54-1.84.86-3.04.86-2.34 0-4.32-1.58-5.03-3.71H.96v2.33A9 9 0 0 0 9 18z"
      />
      <path
        fill={GOOGLE_MARK_COLORS.yellow}
        d="M3.97 10.71A5.4 5.4 0 0 1 3.69 9c0-.59.1-1.17.28-1.71V4.96H.96a9 9 0 0 0 0 8.08l3.01-2.33z"
      />
      <path
        fill={GOOGLE_MARK_COLORS.red}
        d="M9 3.58c1.32 0 2.5.45 3.44 1.35l2.58-2.58C13.46.89 11.43 0 9 0A9 9 0 0 0 .96 4.96l3.01 2.33C4.68 5.16 6.66 3.58 9 3.58z"
      />
    </svg>
  );
}

export function GitHubMark() {
  return (
    <svg viewBox="0 0 16 16" className="h-3.5 w-3.5 shrink-0" aria-hidden="true">
      <path
        fill="currentColor"
        fillRule="evenodd"
        d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82a7.54 7.54 0 0 1 2-.27c.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.01 8.01 0 0 0 16 8c0-4.42-3.58-8-8-8z"
      />
    </svg>
  );
}

/** A quiet text link for the stack layout's link row. */
export const QUIET_LINK =
  "inline-flex items-center gap-1.5 rounded-[var(--eh-radius-sm)] px-1.5 py-1 text-caption font-medium text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)]";

/** Hosted cloud account OIDC sign-in (Apple, Google, GitHub, Email browser PKCE + RFC 8628 device grant), account switcher, delete account & directory manager. */
export function AccountSignInPanel({
  variant = "settings",
  activeServerUrl = null,
  getClient,
  onOpenSession,
  onAuthChange,
  onSkip,
  layout = "card",
  links,
}: AccountSignInPanelProps) {
  const bridge = useMemo(() => getDesktopBridge(), []);
  const { scheme, applyServerThemePage } = useTheme();
  const { pushToast } = useToast();
  const store = useOptionalWorkspaceStoreApi();

  // Open on a Home: the caller's way, or straight into that Home's workspace.
  const openSession = async (session: SessionTokens) => {
    if (onOpenSession) {
      await onOpenSession(session);
      return;
    }
    if (!store) return;
    store.getState().navigate({ kind: "room", roomId: 1 });
    await store.getState().connect({
      primaryUrl: session.serverUrl,
      accessToken: session.accessToken,
      session,
      onThemePage: applyServerThemePage,
    });
  };
  const homeOpener = useOpenHome(openSession);
  const canOpenHomes = variant !== "onboarding" && (onOpenSession !== undefined || store !== null);

  const onAuthChangeRef = useRef(onAuthChange);
  onAuthChangeRef.current = onAuthChange;

  const [auth, setAuth] = useState<AccountAuthState | null>(null);
  const [configOpen, setConfigOpen] = useState(false);
  const [providerDraft, setProviderDraft] = useState<AccountProviderConfig>(DEFAULT_CUSTOM_CONFIG);
  const [addingAnother, setAddingAnother] = useState(false);
  const [linking, setLinking] = useState(false);
  const [copiedCode, setCopiedCode] = useState(false);
  const [deleteDialogOpen, setDeleteDialogOpen] = useState(false);
  const [deleting, setDeleting] = useState(false);

  const updateAuth = (next: AccountAuthState) => {
    setAuth(next);
    onAuthChangeRef.current?.(next);
  };

  useEffect(() => {
    let active = true;
    let receivedLiveEvent = false;
    const unsub = cloudAccountApi.onChange((next) => {
      receivedLiveEvent = true;
      if (active) updateAuth(next);
    });
    cloudAccountApi
      .getStatus()
      .then((initial) => {
        if (!active || receivedLiveEvent) return;
        updateAuth(initial);
        if (initial.defaultConfig) {
          setProviderDraft(initial.defaultConfig);
        }
        if (initial.phase === "signed_in" && initial.machines === null) {
          cloudAccountApi.listMachines().catch(() => undefined);
        }
      })
      .catch(() => undefined);
    return () => {
      active = false;
      unsub();
    };
  }, []);

  const effectiveConfig = (): AccountProviderConfig | undefined => {
    if (auth?.defaultConfig && !configOpen) return undefined;
    if (
      !providerDraft.issuer.trim() ||
      !providerDraft.clientId.trim() ||
      !providerDraft.directoryUrl.trim() ||
      !providerDraft.relayDomain.trim()
    ) {
      return auth?.defaultConfig ?? undefined;
    }
    return providerDraft;
  };

  // True when the app has a provider (built in, from its environment, or a saved account's); otherwise opens the
  // Provider form. Asks main when the status hasn't arrived yet, so a quick click never opens the form by mistake.
  const providerReady = async (): Promise<boolean> => {
    const known = auth ?? (await cloudAccountApi.getStatus().catch(() => null));
    if (known?.configured) return true;
    setConfigOpen(true);
    pushToast({ title: "Enter your cloud provider issuer, client ID, directory, and relay domain", tone: "info" });
    return false;
  };

  const startDeviceSignIn = async () => {
    const cfg = effectiveConfig();
    if (!cfg && !(await providerReady())) return;
    const next = await cloudAccountApi.startDeviceGrant(cfg);
    updateAuth(next);
    setAddingAnother(false);
  };

  const startPkceSignIn = async (provider?: AccountSignInProvider) => {
    const cfg = effectiveConfig();
    if (!cfg && !(await providerReady())) return;
    const next = await cloudAccountApi.startPkce(cfg, provider);
    updateAuth(next);
    setAddingAnother(false);
  };

  const handleDeleteAccount = async () => {
    if (!auth?.activeAccount) return;
    setDeleting(true);
    try {
      const result = await cloudAccountApi.deleteAccount(auth.activeAccount.key);
      updateAuth(result.state);
      setDeleteDialogOpen(false);
      pushToast({
        title: result.deletedRemotely ? "OpenSecond account deleted and local credentials cleared" : "Local account credentials cleared",
        description: result.openedManagementUrl ? "Complete permanent deletion in the account page that opened." : undefined,
        tone: "info",
      });
    } catch (err) {
      pushToast({
        title: "Could not delete account",
        description: err instanceof Error ? err.message : "Error",
        tone: "danger",
      });
    } finally {
      setDeleting(false);
    }
  };

  const handleLinkLocalHut = async () => {
    if (!auth?.activeAccount) return;
    setLinking(true);
    try {
      const client = getClient?.() ?? null;
      await linkLocalHutToAccount(client, activeServerUrl, auth.activeAccount);
      pushToast({ title: "Added this computer to your account", tone: "success" });
    } catch (err) {
      pushToast({
        title: "Could not add this computer",
        description: err instanceof Error ? err.message : "Error",
        tone: "danger",
      });
    } finally {
      setLinking(false);
    }
  };

  const copyDeviceCode = (code: string) => {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      navigator.clipboard.writeText(code).catch(() => undefined);
    }
    setCopiedCode(true);
    setTimeout(() => setCopiedCode(false), 1500);
  };

  const active = auth?.activeAccount ?? null;
  const showSignInControls = !auth || auth.phase === "signed_out" || addingAnother;
  const canLinkLocal = Boolean(active && isLoopbackServerUrl(activeServerUrl) && getClient?.());
  const isOnboarding = variant === "onboarding";
  const stacked = layout === "stack";

  if (variant === "devices") {
    return auth?.phase === "signed_in" && auth.machines?.length ? (
      <Card data-testid="account-computers-card">
        <CardBody className="flex flex-col gap-2 py-4">
          <div className="text-list font-semibold">Your account&apos;s computers</div>
          <div className="text-caption text-[var(--eh-text-muted)]">
            A Home keeps your chats and tasks; a Device runs work for its Home.
          </div>
          <ComputerList machines={auth.machines} {...(canOpenHomes ? { onOpen: homeOpener.open, openingId: homeOpener.openingId } : {})} />
        </CardBody>
        {homeOpener.dialog}
      </Card>
    ) : null;
  }

  const body = (
    <>
      {!stacked && (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <Icon name="cloud" className="h-4 w-4 text-[var(--eh-text)]" aria-hidden="true" />
            <div>
              <div className="text-list font-semibold text-[var(--eh-text)]">
                {isOnboarding ? "Sign in or create an OpenSecond account" : "Your OpenSecond account"}
              </div>
              <div className="text-caption text-[var(--eh-text-muted)]">
                {isOnboarding
                  ? "Optional cloud sync across your devices. You can skip and run OpenSecond locally with no account."
                  : variant === "connect"
                    ? "Sign in to list your computers, or connect directly below."
                    : "Your Homes and Devices, on every computer you sign in on."}
              </div>
            </div>
          </div>

          <div className="flex items-center gap-2">
            {active && (
              <Badge tone="success" dot>
                {active.email ?? active.name ?? active.accountId}
              </Badge>
            )}
            <Button size="sm" variant="ghost" onClick={() => setConfigOpen((v) => !v)}>
              {configOpen ? "Hide provider" : "Provider"}
            </Button>
          </div>
        </div>
      )}

      {configOpen && (
        <div className="grid grid-cols-1 gap-2.5 rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3 sm:grid-cols-2">
          <Input
            label="OIDC Issuer"
            value={providerDraft.issuer}
            onChange={(e) => setProviderDraft((p) => ({ ...p, issuer: e.target.value }))}
            placeholder="https://clerk.opensecond.ai"
          />
          <Input
            label="OAuth Client ID"
            value={providerDraft.clientId}
            onChange={(e) => setProviderDraft((p) => ({ ...p, clientId: e.target.value }))}
            placeholder="opensecond-desktop"
          />
          <Input
            label="Directory URL"
            value={providerDraft.directoryUrl}
            onChange={(e) => setProviderDraft((p) => ({ ...p, directoryUrl: e.target.value }))}
            placeholder="https://relay.opensecond.ai"
          />
          <Input
            label="Relay Domain"
            value={providerDraft.relayDomain}
            onChange={(e) => setProviderDraft((p) => ({ ...p, relayDomain: e.target.value }))}
            placeholder="relay.opensecond.ai"
          />
        </div>
      )}

      {auth?.error && (
        <div
          data-testid="cloud-account-error"
          className="rounded-[var(--eh-radius-md)] bg-[var(--eh-danger-soft)] px-3 py-2 text-caption text-[var(--eh-danger-text)]"
        >
          {auth.error}
        </div>
      )}

      {/* Active Sign-In Flow */}
      {auth?.phase === "signing_in" && auth.signIn && (
        <div
          data-testid="cloud-account-signing-in"
          data-reveal
          className="flex flex-col gap-3 rounded-[10px] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] p-3.5"
        >
          {auth.signIn.kind === "starting" && (
            <div className="text-caption text-[var(--eh-text-muted)]">Asking your account provider for a sign-in session…</div>
          )}

          {auth.signIn.kind === "device_code" && (
            <div className="flex flex-col gap-2.5">
              <div className="text-caption text-[var(--eh-text-muted)]">
                Open the sign-in page in your browser and confirm this one-time code:
              </div>
              <div className="flex flex-wrap items-center gap-2.5">
                <code
                  data-testid="cloud-account-user-code"
                  className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-bg)] px-3 py-1.5 font-mono text-section-title font-semibold tracking-wider text-[var(--eh-text)]"
                >
                  {auth.signIn.userCode}
                </code>
                {auth.signIn.userCode && (
                  <Button
                    size="sm"
                    variant="ghost"
                    iconLeft={
                      copiedCode ? (
                        <Icon name="check" className="h-3.5 w-3.5 text-[var(--eh-success)]" />
                      ) : (
                        <Icon name="copy" className="h-3.5 w-3.5" />
                      )
                    }
                    onClick={() => copyDeviceCode(auth.signIn?.userCode ?? "")}
                  >
                    {copiedCode ? "Copied" : "Copy code"}
                  </Button>
                )}
                {auth.signIn.pageUrl && (
                  <Button
                    size="sm"
                    variant="primary"
                    iconLeft={<Icon name="external-link" className="h-3.5 w-3.5" />}
                    onClick={() => {
                      bridge.shell.openExternal(auth.signIn?.pageUrl ?? "").catch(() => undefined);
                    }}
                  >
                    Open sign-in page
                  </Button>
                )}
              </div>
            </div>
          )}

          {auth.signIn.kind === "pkce_window" && (
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-caption text-[var(--eh-text-muted)]">
                {auth.signIn.provider
                  ? `Finish signing in with ${PROVIDER_LABELS[auth.signIn.provider]} inside the browser window that opened.`
                  : "Finish signing in inside the browser window that opened."}
              </span>
              {auth.signIn.pageUrl && (
                <Button
                  size="sm"
                  variant="secondary"
                  iconLeft={<Icon name="external-link" className="h-3.5 w-3.5" />}
                  onClick={() => {
                    bridge.shell.openExternal(auth.signIn?.pageUrl ?? "").catch(() => undefined);
                  }}
                >
                  Reopen browser
                </Button>
              )}
            </div>
          )}

          <div className="flex justify-end">
            <Button
              size="sm"
              variant="ghost"
              onClick={() => {
                cloudAccountApi.cancelSignIn().catch(() => undefined);
              }}
            >
              Cancel sign-in
            </Button>
          </div>
        </div>
      )}

      {/* Signed Out or Adding Another Account */}
      {showSignInControls && auth?.phase !== "signing_in" && (
        <div className="flex flex-col gap-2.5">
          <div data-testid="cloud-signin-buttons" className={stacked ? "flex flex-col gap-2" : "grid grid-cols-1 gap-2 sm:grid-cols-2"}>
            <Button
              size="md"
              variant="secondary"
              data-testid="cloud-signin-apple"
              iconLeft={<AppleMark />}
              className={cn(
                "justify-center font-medium",
                stacked
                  ? "w-full"
                  : scheme === "dark"
                    ? "border-[var(--eh-border)] bg-white/15 text-[var(--eh-text)] hover:bg-white/22"
                    : "border-black bg-black text-white hover:bg-neutral-800",
              )}
              onClick={() => {
                startPkceSignIn("apple").catch(() => undefined);
              }}
            >
              Continue with Apple
            </Button>
            <Button
              size="md"
              variant="secondary"
              data-testid="cloud-signin-google"
              className={stacked ? "w-full justify-center" : undefined}
              iconLeft={<GoogleMark />}
              onClick={() => {
                startPkceSignIn("google").catch(() => undefined);
              }}
            >
              Continue with Google
            </Button>
            <Button
              size="md"
              variant="secondary"
              data-testid="cloud-signin-github"
              className={stacked ? "w-full justify-center" : undefined}
              iconLeft={<GitHubMark />}
              onClick={() => {
                startPkceSignIn("github").catch(() => undefined);
              }}
            >
              Continue with GitHub
            </Button>
            <Button
              size="md"
              variant={stacked ? "secondary" : "primary"}
              data-testid="cloud-signin-email"
              className={stacked ? "w-full justify-center" : undefined}
              iconLeft={<Icon name="mail" className="h-3.5 w-3.5" />}
              onClick={() => {
                startPkceSignIn("email").catch(() => undefined);
              }}
            >
              Continue with Email
            </Button>
          </div>

          <div
            data-testid="cloud-signin-links"
            className={cn("flex flex-wrap items-center gap-2 pt-0.5", stacked ? "justify-center" : "justify-between")}
          >
            {stacked && links}
            {stacked && links !== undefined && (
              <span aria-hidden="true" className="text-caption text-[var(--eh-text-faint)]">
                ·
              </span>
            )}
            {stacked ? (
              <button
                type="button"
                data-testid="cloud-signin-device"
                className={QUIET_LINK}
                onClick={() => {
                  startDeviceSignIn().catch(() => undefined);
                }}
              >
                Sign in with device code
              </button>
            ) : (
              <Button
                size="sm"
                variant="ghost"
                data-testid="cloud-signin-device"
                iconLeft={<Icon name="key" className="h-3.5 w-3.5" />}
                onClick={() => {
                  startDeviceSignIn().catch(() => undefined);
                }}
              >
                Sign in with Device Code
              </Button>
            )}
            {addingAnother && (
              <Button size="sm" variant="ghost" onClick={() => setAddingAnother(false)}>
                Done
              </Button>
            )}
          </div>
        </div>
      )}

      {/* Prominent Onboarding Skip Option */}
      {isOnboarding && onSkip && auth?.phase !== "signed_in" && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--eh-border-subtle)] pt-3">
          <span className="text-caption text-[var(--eh-text-muted)]">Skip to set up this computer on its own, with no account.</span>
          <Button size="md" variant="secondary" data-testid="onboarding-skip-account" onClick={onSkip}>
            Skip for now
          </Button>
        </div>
      )}

      {/* Signed In: Multi-Account Switcher, the account's computers & Delete Account */}
      {active && auth?.phase === "signed_in" && (
        <div className="flex flex-col gap-3">
          {active.unkeptReason && (
            <div className="text-caption text-[var(--eh-text-muted)]">Signed in until the app quits: {active.unkeptReason}</div>
          )}

          <div className="flex flex-wrap items-end justify-between gap-2">
            {auth.accounts.length > 1 ? (
              <div className="min-w-[220px] flex-1">
                <Select
                  label="Active cloud account"
                  value={active.key}
                  onChange={(nextKey) => {
                    cloudAccountApi.switchAccount(nextKey).catch(() => undefined);
                  }}
                  options={auth.accounts.map((acc) => ({
                    value: acc.key,
                    label: acc.email ?? acc.name ?? acc.accountId,
                    description: acc.relayDomain,
                  }))}
                />
              </div>
            ) : (
              <div className="text-caption text-[var(--eh-text-muted)]">
                Signed in as <span className="font-medium text-[var(--eh-text)]">{active.email ?? active.accountId}</span> ·{" "}
                <span className="font-mono">{active.relayDomain}</span>
              </div>
            )}

            <div className="flex flex-wrap items-center gap-1.5">
              <Button
                size="sm"
                variant="ghost"
                iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />}
                onClick={() => setAddingAnother((v) => !v)}
              >
                Add account
              </Button>
              <Button
                size="sm"
                variant="ghost"
                iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
                loading={auth.fetchingMachines}
                onClick={() => {
                  cloudAccountApi.listMachines().catch(() => undefined);
                }}
              >
                Refresh
              </Button>
              <Button
                size="sm"
                variant="ghost"
                iconLeft={<Icon name="log-out" className="h-3.5 w-3.5" />}
                onClick={() => {
                  cloudAccountApi.signOut(active.key).catch(() => undefined);
                }}
              >
                Sign out
              </Button>
            </div>
          </div>

          {/* Directory Machines List */}
          <div className="flex flex-col gap-2 rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3">
            <div className="flex items-center justify-between gap-2">
              <span className="text-caption font-semibold uppercase tracking-wider text-[var(--eh-text-faint)]">
                Your computers ({auth.machines?.length ?? 0})
              </span>
              {variant === "settings" && (
                <Button
                  size="sm"
                  variant="secondary"
                  disabled={!canLinkLocal || linking}
                  loading={linking}
                  onClick={() => {
                    handleLinkLocalHut().catch(() => undefined);
                  }}
                >
                  Add this computer
                </Button>
              )}
            </div>

            {auth.machines === null ? (
              <div className="text-caption text-[var(--eh-text-muted)]">Fetching your computers…</div>
            ) : auth.machines.length === 0 ? (
              <div className="text-caption text-[var(--eh-text-muted)]">No computers in your account yet.</div>
            ) : (
              <ComputerList
                machines={auth.machines}
                {...(variant === "connect" ? { homeLabel: "Server" } : {})}
                {...(canOpenHomes ? { onOpen: homeOpener.open, openingId: homeOpener.openingId } : {})}
                onUnlink={(machine) => {
                  cloudAccountApi.unlinkMachine(machine.id).catch((err) => {
                    pushToast({
                      title: "Could not unlink this computer",
                      description: err instanceof Error ? err.message : "Error",
                      tone: "danger",
                    });
                  });
                }}
              />
            )}

            {variant === "settings" && !canLinkLocal && (
              <div className="text-caption text-[var(--eh-text-faint)]">Needs this computer's own server running.</div>
            )}
          </div>

          {/* Danger Zone: Self-Service Account Deletion (Settings territory, not onboarding's stack) */}
          {!stacked && (
            <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--eh-border-subtle)] pt-3">
              <div className="text-caption text-[var(--eh-text-muted)]">
                Permanently remove your OpenSecond cloud account and clear its local encrypted tokens.
              </div>
              <Button
                size="sm"
                variant="danger"
                data-testid="cloud-delete-account-button"
                iconLeft={<Icon name="trash" className="h-3.5 w-3.5" />}
                onClick={() => setDeleteDialogOpen(true)}
              >
                Delete account
              </Button>
            </div>
          )}
        </div>
      )}
    </>
  );

  const dialogs = (
    <>
      {homeOpener.dialog}

      <Dialog
        open={deleteDialogOpen}
        onOpenChange={(next) => {
          if (!deleting) setDeleteDialogOpen(next);
        }}
        size="sm"
        title="Delete your OpenSecond account?"
        footer={
          <>
            <Button
              size="sm"
              variant="ghost"
              disabled={deleting}
              data-testid="cancel-delete-account-button"
              onClick={() => setDeleteDialogOpen(false)}
            >
              Cancel
            </Button>
            <Button
              size="sm"
              variant="danger"
              loading={deleting}
              data-testid="confirm-delete-account-button"
              onClick={() => {
                handleDeleteAccount().catch(() => undefined);
              }}
            >
              Delete account
            </Button>
          </>
        }
      >
        <div
          data-testid="delete-account-dialog-content"
          className="flex flex-col gap-2.5 text-list leading-relaxed text-[var(--eh-text-muted)]"
        >
          <p>
            This permanently deletes your OpenSecond account (
            <span className="font-medium text-[var(--eh-text)]">{active?.email ?? active?.accountId ?? "signed-in account"}</span>) and
            immediately removes its local encrypted credentials from this computer.
          </p>
          <p>
            The chats and tasks on this computer stay untouched. If your provider requires an extra browser confirmation step, the account
            security page will open automatically.
          </p>
        </div>
      </Dialog>
    </>
  );

  if (stacked) {
    return (
      <div data-testid="cloud-account-panel" data-layout="stack" className="flex w-full flex-col gap-3">
        {body}
        {dialogs}
      </div>
    );
  }
  return (
    <Card data-testid="cloud-account-panel">
      <CardBody className="flex flex-col gap-3.5 py-4">{body}</CardBody>
      {dialogs}
    </Card>
  );
}
