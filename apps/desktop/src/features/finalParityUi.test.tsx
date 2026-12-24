import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { formatMachineLastSeen, isLoopbackServerUrl } from "@/api/account.ts";
import type { ChatMsg, OpenSecondState, TaskArtifact } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { AccountSignInPanel } from "@/features/account/AccountSignInPanel.tsx";
import { BranchTaskDialog } from "@/features/chat/BranchTaskDialog.tsx";
import {
  fitVideoDimensions,
  formatVideoClock,
  formatVideoClockLine,
  InlineVideoPlayer,
  videoProgressShare,
} from "@/features/chat/InlineVideoPlayer.tsx";
import {
  buildExplainSimplyPrompt,
  buildExtraMessageMenuEntries,
  deriveBranchTaskTitle,
  extractWebLinks,
  formatForPasting,
} from "@/features/chat/messageExtraActions.ts";
import { buildXIntentUrl, formatCompactCount, formatXPostFacts, XReplyCard } from "@/features/chat/XReplyCard.tsx";
import { clearHeicPreviewCache, decodeHeicBytesToBlobUrl, isHeicFile } from "@/features/fileViewer/heicClient.ts";
import { LockScreen } from "@/features/lock/LockScreen.tsx";
import { OnboardingFlow } from "@/features/onboarding/OnboardingFlow.tsx";
import { SettingsPrivacyPane } from "@/features/settings/SettingsPrivacyUpdatesShortcutsPanes.tsx";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type {
  AccountAuthState,
  AccountProviderConfig,
  AccountSignInProvider,
  OpenSecondBridge,
  LockSnapshot,
  SnapshotWorkspaceData,
} from "@/shared/ipc.ts";
import { clearAllOfflineCache, reconcileHydratedRoomMessages, sanitizeStateForCache } from "@/state/offlineCache.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";

const originalBridge = typeof window !== "undefined" ? window.opensecond : undefined;

afterEach(async () => {
  cleanup();
  clearHeicPreviewCache();
  await clearAllOfflineCache().catch(() => undefined);
  if (typeof window !== "undefined") {
    if (originalBridge) {
      window.opensecond = originalBridge;
    } else {
      delete window.opensecond;
    }
  }
});

function renderWithApp(ui: React.ReactNode, store = createWorkspaceStore({ demoMode: "preview" })) {
  return {
    store,
    ...render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    ),
  };
}

function makeBridgeMock(overrides: Partial<OpenSecondBridge> = {}): OpenSecondBridge {
  const base = getDesktopBridge();
  return {
    ...base,
    ...overrides,
  };
}

describe("LockScreen & Settings Privacy App Lock controls", () => {
  const baseSnap: LockSnapshot = {
    enabled: true,
    lockOnHide: true,
    idleTimeoutMs: 300_000,
    locked: true,
    hidden: false,
    covered: true,
    couldntAsk: false,
    unlocking: false,
    biometricAvailable: true,
    platformSupportsTouchId: true,
  };

  it("renders locked cover, couldntAsk copy, hidden cover without unlock button, and triggers unlock", () => {
    const onUnlock = vi.fn();
    const { rerender } = render(
      <ThemeProvider>
        <LockScreen snapshot={{ ...baseSnap, couldntAsk: true }} onUnlock={onUnlock} />
      </ThemeProvider>,
    );

    expect(screen.getByTestId("app-lock-cover")).toBeInTheDocument();
    expect(screen.getByText("OpenSecond is locked")).toBeInTheDocument();
    expect(screen.getByTestId("lock-couldnt-ask")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("lock-unlock-button"));
    expect(onUnlock).toHaveBeenCalledTimes(1);

    // Covered solely because windows are hidden: no Unlock button
    rerender(
      <ThemeProvider>
        <LockScreen snapshot={{ ...baseSnap, locked: false, hidden: true, covered: true }} onUnlock={onUnlock} />
      </ThemeProvider>,
    );
    expect(screen.getByTestId("app-lock-cover")).toBeInTheDocument();
    expect(screen.queryByTestId("lock-unlock-button")).toBeNull();
  });

  it("wires SettingsPrivacyPane App Lock preferences and Lock now button to IPC bridge", async () => {
    const updatePrefs = vi.fn((patch: Partial<LockSnapshot>) => Promise.resolve({ ...baseSnap, ...patch }));
    const lockNow = vi.fn(() => Promise.resolve({ ...baseSnap, locked: true, covered: true }));
    window.opensecond = makeBridgeMock({
      lock: {
        getStatus: () => Promise.resolve({ ...baseSnap, enabled: false, locked: false, covered: false }),
        updatePrefs,
        lockNow,
        unlock: () => Promise.resolve({ ...baseSnap, locked: false, covered: false }),
        onChange: () => () => undefined,
      },
    });

    renderWithApp(<SettingsPrivacyPane />);
    await waitFor(() => expect(screen.getByTestId("settings-app-lock-card")).toBeInTheDocument());
    expect(screen.queryByText(/Dark Room/i)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("switch", { name: /Require unlock at launch/i }));
    await waitFor(() => expect(updatePrefs).toHaveBeenCalledWith({ enabled: true }));

    fireEvent.click(screen.getByRole("button", { name: /^Lock now$/i }));
    await waitFor(() => expect(lockNow).toHaveBeenCalledTimes(1));
  });
});

describe("AccountSignInPanel & Cloud Account helpers", () => {
  it("enforces loopback check and relative last-seen formatting", () => {
    expect(isLoopbackServerUrl("http://127.0.0.1:18990")).toBe(true);
    expect(isLoopbackServerUrl("http://localhost:18990")).toBe(true);
    expect(isLoopbackServerUrl("https://remote.example.com")).toBe(false);
    expect(formatMachineLastSeen(null, 1_000_000)).toBe("Never connected");
    expect(formatMachineLastSeen(1_000_000 - 120_000, 1_000_000)).toBe("2m ago");
  });

  it("renders signed-out controls, device-grant flow, multi-account switcher, and 2-step unlink confirmation", async () => {
    const accountListenerRef: { fn: ((state: AccountAuthState) => void) | null } = { fn: null };
    const acc1 = {
      key: "https://auth.example.com::acct-1",
      accountId: "acct-1",
      email: "first@example.com",
      issuer: "https://auth.example.com",
      clientId: "cli-1",
      directoryUrl: "https://relay.example.com",
      relayDomain: "relay.example.com",
      expiresAt: 9999999999,
    };
    const acc2 = {
      ...acc1,
      key: "https://auth.example.com::acct-2",
      accountId: "acct-2",
      email: "second@example.com",
    };

    let currentState: AccountAuthState = {
      configured: true,
      defaultConfig: {
        issuer: "https://auth.example.com",
        clientId: "cli-1",
        directoryUrl: "https://relay.example.com",
        relayDomain: "relay.example.com",
      },
      phase: "signed_out",
      activeAccount: null,
      accounts: [],
      signIn: null,
      machines: null,
      fetchingMachines: false,
      error: null,
    };

    const unlinkMachine = vi.fn((id: string) => {
      currentState = {
        ...currentState,
        machines: (currentState.machines ?? []).filter((m) => m.id !== id),
      };
      accountListenerRef.fn?.(currentState);
      return Promise.resolve();
    });

    const switchAccount = vi.fn((key: string) => {
      const picked = currentState.accounts.find((a) => a.key === key) ?? null;
      currentState = { ...currentState, activeAccount: picked };
      accountListenerRef.fn?.(currentState);
      return Promise.resolve(currentState);
    });

    window.opensecond = makeBridgeMock({
      account: {
        getStatus: () => Promise.resolve(currentState),
        startDeviceGrant: () => {
          currentState = {
            ...currentState,
            phase: "signing_in",
            signIn: { kind: "device_code", userCode: "ABCD-1234", pageUrl: "https://auth.example.com/activate" },
          };
          return Promise.resolve(currentState);
        },
        startPkce: () => Promise.resolve(currentState),
        cancelSignIn: () => Promise.resolve({ ...currentState, phase: "signed_out", signIn: null }),
        switchAccount,
        signOut: () => Promise.resolve({ ...currentState, phase: "signed_out", activeAccount: null, accounts: [], machines: null }),
        deleteAccount: () => Promise.resolve({ state: currentState, deletedRemotely: false, openedManagementUrl: null }),
        listMachines: () => Promise.resolve(currentState.machines ?? []),
        linkMachine: () => Promise.reject(new Error("unused")),
        unlinkMachine,
        onChange: (cb) => {
          accountListenerRef.fn = cb;
          return () => {
            accountListenerRef.fn = null;
          };
        },
      },
    });

    renderWithApp(<AccountSignInPanel variant="settings" activeServerUrl="http://127.0.0.1:18990" />);
    await waitFor(() => expect(screen.getByTestId("cloud-signin-device")).toBeInTheDocument());

    fireEvent.click(screen.getByTestId("cloud-signin-device"));
    expect(await screen.findByTestId("cloud-account-user-code")).toHaveTextContent("ABCD-1234");

    // Transition via push event to signed-in with 2 accounts & 1 linked hut
    currentState = {
      ...currentState,
      phase: "signed_in",
      activeAccount: acc1,
      accounts: [acc1, acc2],
      signIn: null,
      machines: [
        {
          id: "hut-1",
          publicKey: "pk-1",
          name: "Home Hut",
          relayUrl: "wss://relay.example.com/v1/sealed/hut-1",
          connected: true,
          lastSeen: Date.now(),
          linkedAt: Date.now() - 10_000,
        },
      ],
    };
    accountListenerRef.fn?.(currentState);

    expect(await screen.findByText("Home Hut")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("unlink-machine-hut-1"));
    expect(screen.getByTestId("confirm-unlink-machine-hut-1")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("confirm-unlink-machine-hut-1"));
    await waitFor(() => expect(unlinkMachine).toHaveBeenCalledWith("hut-1"));
  });

  it("renders Apple/Google/GitHub/Email inline on the Lite page of Flow B onboarding, and confirms Delete Account", async () => {
    const startPkce = vi.fn<(cfg?: AccountProviderConfig, provider?: AccountSignInProvider) => Promise<AccountAuthState>>(() =>
      Promise.resolve(currentBase()),
    );
    const deleteAccount = vi.fn(() => Promise.resolve({ state: currentBase(), deletedRemotely: true, openedManagementUrl: null }));

    function currentBase(): AccountAuthState {
      return {
        configured: true,
        defaultConfig: {
          issuer: "https://auth.example.com",
          clientId: "cli-1",
          directoryUrl: "https://relay.example.com",
          relayDomain: "relay.example.com",
        },
        phase: "signed_out",
        activeAccount: null,
        accounts: [],
        signIn: null,
        machines: null,
        fetchingMachines: false,
        error: null,
      };
    }

    let state = currentBase();
    const listeners = new Set<(s: AccountAuthState) => void>();

    window.opensecond = makeBridgeMock({
      account: {
        ...getDesktopBridge().account,
        getStatus: () => Promise.resolve(state),
        startPkce: (cfg, provider) => {
          startPkce(cfg, provider).catch(() => undefined);
          state = {
            ...state,
            phase: "signing_in",
            signIn: {
              kind: "pkce_window",
              ...(provider ? { provider } : {}),
              pageUrl: `https://auth.example.com/authorize?provider=${provider}`,
            },
          };
          for (const l of listeners) l(state);
          return Promise.resolve(state);
        },
        cancelSignIn: () => {
          state = currentBase();
          for (const l of listeners) l(state);
          return Promise.resolve(state);
        },
        deleteAccount: (key) => {
          deleteAccount().catch(() => undefined);
          state = {
            ...currentBase(),
            accounts: state.accounts.filter((a) => a.key !== key),
          };
          for (const l of listeners) l(state);
          return Promise.resolve({ state, deletedRemotely: true, openedManagementUrl: null });
        },
        onChange: (cb) => {
          listeners.add(cb);
          return () => listeners.delete(cb);
        },
      },
    });

    const noopHut = {
      available: true,
      running: true,
      url: "http://127.0.0.1:18990",
      port: 18990,
      binaryPath: null,
      dataDir: "~/.local/share/opensecond/hut",
      logPath: "~/.local/state/opensecond/hut.log",
      keep: { whenClosed: false, atLogin: false },
      error: null,
    };

    renderWithApp(
      <OnboardingFlow
        onStartHut={() => Promise.resolve(noopHut)}
        onMintLocalPairCode={() => Promise.resolve("PAIR-1000")}
        onSaveSession={() => Promise.resolve()}
        onSyncServerTheme={vi.fn()}
      />,
    );

    // Step 1 starts nothing; Get started opens Think, and its Lite link signs in on the Lite page.
    fireEvent.click(screen.getByTestId("onboarding-get-started"));
    fireEvent.click(screen.getByTestId("onboarding-continue"));
    expect(await screen.findByTestId("onboarding-step-ai")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("onboarding-choice-lite"));
    expect(await screen.findByTestId("lite-signin-box")).toBeInTheDocument();

    const appleBtn = await screen.findByTestId("cloud-signin-apple");
    // The same calm vertical stack as the Connect screen.
    expect(screen.getByTestId("cloud-account-panel")).toHaveAttribute("data-layout", "stack");
    expect(screen.getByTestId("cloud-signin-buttons").className).toContain("flex-col");
    const googleBtn = screen.getByTestId("cloud-signin-google");
    const githubBtn = screen.getByTestId("cloud-signin-github");
    const emailBtn = screen.getByTestId("cloud-signin-email");

    // Verify Apple HIG ordering: Apple first, then Google, GitHub, Email
    const providerButtons = [appleBtn, googleBtn, githubBtn, emailBtn];
    expect(providerButtons.map((b) => b.textContent?.trim())).toEqual([
      "Continue with Apple",
      "Continue with Google",
      "Continue with GitHub",
      "Continue with Email",
    ]);

    for (const [btn, expectedProvider] of [
      [appleBtn, "apple"],
      [googleBtn, "google"],
      [githubBtn, "github"],
      [emailBtn, "email"],
    ] as const) {
      fireEvent.click(await screen.findByTestId(`cloud-signin-${expectedProvider}`));
      await waitFor(() => expect(startPkce).toHaveBeenLastCalledWith(undefined, expectedProvider));
      expect(await screen.findByTestId("cloud-account-signing-in")).toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: /Cancel sign-in/i }));
      await waitFor(() => expect(screen.getByTestId(`cloud-signin-${expectedProvider}`)).toBeInTheDocument());
      expect(btn).toBeTruthy();
    }

    // Signing in never leaves the Lite page.
    expect(screen.getByTestId("onboarding-lite-panel")).toBeInTheDocument();

    // When signed in, Delete account opens confirmation dialog and wipes local credentials upon confirm
    const acc = {
      key: "https://auth.example.com::acct-del",
      accountId: "acct-del",
      email: "del@example.com",
      issuer: "https://auth.example.com",
      clientId: "cli-1",
      directoryUrl: "https://relay.example.com",
      relayDomain: "relay.example.com",
      expiresAt: 9999999999,
    };
    state = { ...currentBase(), phase: "signed_in", activeAccount: acc, accounts: [acc], machines: [] };
    for (const l of listeners) l(state);

    // Signed in inline: the card now offers Start free right where the sign-in was.
    expect(await screen.findByTestId("onboarding-start-lite-btn")).toBeInTheDocument();

    // Signed in, Connect then Sign in goes straight to the account's servers, without account management.
    // Back from Lite returns to Your AI, then Where it lives, then the welcome.
    fireEvent.click(screen.getByTestId("onboarding-back"));
    fireEvent.click(screen.getByTestId("onboarding-back"));
    fireEvent.click(screen.getByTestId("onboarding-back"));
    fireEvent.click(screen.getByTestId("onboarding-connect-link"));
    fireEvent.click(screen.getByTestId("onboarding-sign-in"));
    expect(await screen.findByText("del@example.com")).toBeInTheDocument();
    expect(screen.queryByTestId("cloud-delete-account-button")).toBeNull();

    // Delete account lives in Settings › Account.
    cleanup();
    renderWithApp(<AccountSignInPanel variant="settings" />);
    fireEvent.click(await screen.findByTestId("cloud-delete-account-button"));
    expect(screen.getByTestId("delete-account-dialog-content")).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("cancel-delete-account-button"));
    expect(deleteAccount).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("cloud-delete-account-button"));
    fireEvent.click(screen.getByTestId("confirm-delete-account-button"));
    await waitFor(() => expect(deleteAccount).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByTestId("cloud-delete-account-button")).toBeNull());
  });
});

describe("BranchTaskDialog & messageExtraActions", () => {
  it("builds paste text, web links, Explain simply prompts, and Branch titles accurately", () => {
    expect(formatForPasting("# Heading\nSee **bold** and [doc](https://example.com/doc) and [example.com](https://example.com/).")).toBe(
      "Heading\nSee *bold* and doc (https://example.com/doc) and example.com.",
    );

    const links = extractWebLinks("Check [guide](https://a.example.com/1) and www.example.org and `https://ignored.local`.");
    expect(links).toEqual([
      { label: "Copy a.example.com", url: "https://a.example.com/1", host: "a.example.com" },
      { label: "Copy www.example.org", url: "https://www.example.org", host: "www.example.org" },
    ]);

    expect(buildExplainSimplyPrompt("See [the plan](https://example.com) now")).toBe(
      "Explain this in simpler words, with a real example: “See the plan now…”",
    );

    expect(deriveBranchTaskTitle("## Investigate flaky test\nSecond line")).toBe("Investigate flaky test");
    expect(deriveBranchTaskTitle("   ")).toBe("Follow-up thread");
    expect(deriveBranchTaskTitle("x".repeat(95)).endsWith("…")).toBe(true);

    const theirs: ChatMsg = {
      id: 10,
      mine: false,
      time: "10:00",
      at: "2026-12-03T10:00:00Z",
      text: "Answer with https://example.com/a",
    };
    const theirsEntries = buildExtraMessageMenuEntries({
      message: theirs,
      onCopyLink: vi.fn(),
      onExplainSimply: vi.fn(),
      onBranchAsTask: vi.fn(),
    });
    expect(theirsEntries.some((e) => e.id === "explain-simply")).toBe(true);
    expect(theirsEntries.some((e) => e.id === "branch-as-task")).toBe(true);
    expect(theirsEntries.some((e) => e.id === "copy-link-0" && "label" in e && e.label === "Copy Link")).toBe(true);

    const mine: ChatMsg = { id: 11, mine: true, time: "10:01", at: "2026-12-03T10:01:00Z", text: "My note" };
    const mineEntries = buildExtraMessageMenuEntries({
      message: mine,
      onCopyLink: vi.fn(),
      onExplainSimply: vi.fn(),
      onBranchAsTask: vi.fn(),
    });
    expect(mineEntries.some((e) => e.id === "explain-simply")).toBe(false);
    expect(mineEntries.some((e) => e.id === "branch-as-task")).toBe(true);
  });

  it("validates empty title in BranchTaskDialog and submits cleanly", async () => {
    const onBranched = vi.fn();
    const onClose = vi.fn();
    const msg: ChatMsg = {
      id: 42,
      mine: false,
      time: "12:00",
      at: "2026-12-03T12:00:00Z",
      text: "# Audit deploy checklist\nMore details",
    };

    renderWithApp(<BranchTaskDialog message={msg} onClose={onClose} onBranched={onBranched} />);
    const input = screen.getByLabelText<HTMLInputElement>("Thread title");
    expect(input.value).toBe("Audit deploy checklist");

    fireEvent.change(input, { target: { value: "   " } });
    fireEvent.click(screen.getByTestId("branch-task-submit"));
    expect(await screen.findByTestId("branch-task-error")).toHaveTextContent("Give the thread a title.");

    fireEvent.change(input, { target: { value: "Verify deploy gate" } });
    fireEvent.click(screen.getByTestId("branch-task-submit"));
    await waitFor(() => expect(onBranched).toHaveBeenCalledTimes(1));
    expect(onBranched.mock.calls[0]?.[0]).toMatchObject({ anchor: 42, ok: true });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});

describe("XReplyCard, InlineVideoPlayer & heicClient", () => {
  const sampleArtifact: TaskArtifact = {
    id: 77,
    kind: "x_reply",
    name: "@builder",
    url: "https://x.com/builder/status/123",
    at: "2026-12-03T10:00:00Z",
    x: {
      post_url: "https://x.com/builder/status/123",
      post_id: "123",
      author: "builder",
      author_name: "Builder",
      followers: 1_234,
      posted_at: "2026-12-03T07:00:00Z",
      post_text: "Shipping desktop release notes today.",
      metrics: { likes: 40 },
      check: "Confirm release version before posting.",
      replies: [
        { text: "Congrats on shipping!", why: "Warm and concise.", label: "Option A", style: "Friendly" },
        { text: "Clean rollout!", why: "Direct.", label: "Option B", intent_url: "file:///Applications/Calculator.app" },
      ],
      room: {
        winners_pattern: "Specific numbers outperform vague praise",
        top_replies: [{ author: "top", text: "Sub-200ms cold start is huge", likes: 88, url: "https://x.com/top/status/1" }],
      },
    },
  };

  it("formats X counts/facts, rejects unsafe intent URLs, and handles Reply/Posted actions", async () => {
    expect(formatCompactCount(950)).toBe("950");
    expect(formatCompactCount(12_000)).toBe("12K");
    expect(formatCompactCount(3_450_000)).toBe("3.4M");
    expect(formatXPostFacts(sampleArtifact.x!, Date.parse("2026-12-03T10:00:00Z"))).toBe("1.2K followers · 3 hours ago · 40 likes");

    expect(buildXIntentUrl(sampleArtifact.x!, sampleArtifact.x!.replies![1]!)).toBe(
      "https://x.com/intent/tweet?in_reply_to=123&text=Clean%20rollout!",
    );

    const onOpenExternal = vi.fn();
    const onMarkPosted = vi.fn(() => Promise.resolve());
    renderWithApp(<XReplyCard artifact={sampleArtifact} compact={false} onOpenExternal={onOpenExternal} onMarkPosted={onMarkPosted} />);

    expect(screen.getByText(/Winning there: Specific numbers/)).toBeInTheDocument();
    const replyBtns = screen.getAllByRole("button", { name: "Reply on X" });
    fireEvent.click(replyBtns[0]!);
    expect(onOpenExternal).toHaveBeenCalledWith("https://x.com/intent/tweet?in_reply_to=123&text=Congrats%20on%20shipping!");

    const postedBtns = screen.getAllByRole("button", { name: "Posted" });
    fireEvent.click(postedBtns[0]!);
    await waitFor(() => expect(onMarkPosted).toHaveBeenCalledWith(77, 0));
  });

  it("computes inline video geometry/clocks and triggers expand to FileViewer", () => {
    expect(fitVideoDimensions([1920, 1080], [420, 320])).toEqual([420, 236.25]);
    expect(fitVideoDimensions([200, 100], [420, 320])).toEqual([200, 100]);
    expect(fitVideoDimensions(null, [320, 320])).toEqual([320, 180]);
    expect(formatVideoClock(7.9)).toBe("0:07");
    expect(formatVideoClock(3723)).toBe("1:02:03");
    expect(formatVideoClockLine(12, 63)).toBe("0:12 / 1:03");
    expect(videoProgressShare(30, 60)).toBeCloseTo(0.5);

    const onExpand = vi.fn();
    renderWithApp(
      <InlineVideoPlayer file={{ name: "demo.mp4", url: "https://example.com/demo.mp4", kind: "video" }} onExpand={onExpand} />,
    );
    expect(screen.getByTestId("inline-video-player")).toBeInTheDocument();
    expect(screen.getByRole("slider", { name: "Playback position" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Expand video in viewer" }));
    expect(onExpand).toHaveBeenCalledWith({ name: "demo.mp4", url: "https://example.com/demo.mp4", kind: "video" });
  });

  it("decodes HEIC bytes with LRU caching and surfaces unsupported reason gracefully", async () => {
    expect(isHeicFile("photo.HEIC")).toBe(true);
    expect(isHeicFile("photo.png", "image/heif")).toBe(true);
    expect(isHeicFile("photo.png")).toBe(false);

    const decodeHeic = vi
      .fn()
      .mockResolvedValueOnce({ ok: true, mimeType: "image/png", bytes: new Uint8Array([137, 80, 78, 71]) })
      .mockResolvedValueOnce({ ok: false, reason: "Decoder unavailable" });

    window.opensecond = makeBridgeMock({
      files: {
        ...getDesktopBridge().files,
        decodeHeic,
      },
    });

    const first = await decodeHeicBytesToBlobUrl("heic-key-1", new Uint8Array([1, 2, 3]));
    expect(first.ok).toBe(true);
    const second = await decodeHeicBytesToBlobUrl("heic-key-1", new Uint8Array([1, 2, 3]));
    expect(second).toEqual(first);
    expect(decodeHeic).toHaveBeenCalledTimes(1);

    const fail = await decodeHeicBytesToBlobUrl("heic-key-2", new Uint8Array([4, 5, 6]));
    expect(fail).toEqual({ ok: false, reason: "Decoder unavailable" });
  });
});

describe("offlineCache sanitization, cold-start hydration & live reconciliation", () => {
  it("sanitizes transient fields and caps cached messages at 200", () => {
    const msgs: ChatMsg[] = Array.from({ length: 240 }, (_, i) => ({
      id: i + 1,
      mine: i % 2 === 0,
      text: `msg ${i + 1}`,
      time: "12:00",
      at: "2026-12-03T12:00:00Z",
    }));
    const rawState: OpenSecondState = {
      on: true,
      busy: true,
      live: { text: "streaming", doing: "thinking" },
      unread: false,
      pending: 0,
      auth: { mode: "enforce", bound: true, devices: [{ id: 1, name: "Device" }] },
      queued: [{ id: 999, text: "queued", at: "2026-12-03T12:00:00Z" }],
      chat: msgs,
      earlier: true,
      room: 1,
      rooms: [],
    };

    const sanitized = sanitizeStateForCache(rawState);
    expect(sanitized.busy).toBe(false);
    expect(sanitized.live).toBeNull();
    expect(sanitized.auth).toBeNull();
    expect(sanitized.queued).toEqual([]);
    expect(sanitized.chat).toHaveLength(200);
    expect(sanitized.chat[0]?.id).toBe(41);

    const merged = reconcileHydratedRoomMessages(
      [{ id: 1, mine: false, text: "stale", time: "10:00", at: "2026-12-03T10:00:00Z" }],
      [
        { id: 1, mine: false, text: "fresh", time: "10:00", at: "2026-12-03T10:00:00Z" },
        { id: 2, mine: true, text: "newer", time: "10:01", at: "2026-12-03T10:01:00Z" },
      ],
    );
    expect(merged.map((m) => m.text)).toEqual(["fresh", "newer"]);
  });

  it("hydrates cached workspace immediately before /api/state arrives, reconciles, and clears on disconnect/hut switch", async () => {
    const cachedState: OpenSecondState = {
      on: true,
      busy: false,
      unread: false,
      pending: 0,
      chat: [{ id: 10, mine: false, text: "Cached cold-start message", time: "09:00", at: "2026-12-03T09:00:00Z" }],
      earlier: false,
      room: 1,
      rooms: [],
      emberName: { name: "Cached Ember", custom: false, at: null },
    };

    const clearServer = vi.fn(() => Promise.resolve());
    const cachedWorkspace: SnapshotWorkspaceData = {
      serverUrl: "http://127.0.0.1:18990",
      activeRoom: 1,
      savedAt: "2026-12-03T09:00:00Z",
      state: cachedState,
    };

    window.opensecond = makeBridgeMock({
      cache: {
        ...getDesktopBridge().cache,
        readWorkspace: vi.fn(() => Promise.resolve(cachedWorkspace)),
        readRoom: vi.fn(() =>
          Promise.resolve({
            serverUrl: "http://127.0.0.1:18990",
            roomId: 1,
            savedAt: "2026-12-03T09:00:00Z",
            messages: cachedState.chat,
          }),
        ),
        clearServer,
      },
    });

    const livePayload: OpenSecondState = {
      ...cachedState,
      emberName: { name: "Live Ember", custom: false, at: null },
      chat: [
        { id: 10, mine: false, text: "Cached cold-start message", time: "09:00", at: "2026-12-03T09:00:00Z" },
        { id: 11, mine: true, text: "Live message", time: "09:05", at: "2026-12-03T09:05:00Z" },
      ],
    };

    const liveStateResolver: { fn: ((res: Response) => void) | null } = { fn: null };
    const delayedFetch: typeof fetch = vi.fn((input: RequestInfo | URL): Promise<Response> => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (url.startsWith("http://127.0.0.1:18990") && url.includes("/api/state")) {
        return new Promise<Response>((resolve) => {
          liveStateResolver.fn = resolve;
        });
      }
      if (url.includes("/api/state")) {
        return Promise.resolve(new Response(JSON.stringify(livePayload), { status: 200 }));
      }
      if (url.includes("/api/theme")) {
        return Promise.resolve(new Response(JSON.stringify({ appearance: "light", preset: "hearth" }), { status: 200 }));
      }
      if (url.includes("/api/live")) {
        return Promise.resolve(new Response("", { status: 200, headers: { "Content-Type": "text/event-stream" } }));
      }
      return Promise.resolve(new Response(JSON.stringify({ ok: true }), { status: 200 }));
    });

    const store = createWorkspaceStore({ fetchImpl: delayedFetch, demoMode: null });
    const connectPromise = store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok-1" });

    // Cold-start hydration populates store BEFORE live /api/state resolves
    await waitFor(() => expect(store.getState().roomMessages[1]?.[0]?.text).toBe("Cached cold-start message"));
    expect(store.getState().state?.emberName?.name).toBe("Cached Ember");

    // Now live /api/state resolves and reconciles cleanly
    liveStateResolver.fn?.(new Response(JSON.stringify(livePayload), { status: 200 }));
    await connectPromise;

    expect(store.getState().state?.emberName?.name).toBe("Live Ember");
    expect(store.getState().roomMessages[1]?.map((m) => m.id)).toEqual([10, 11]);

    // Switching huts clears previous server cache; disconnect clears current server cache
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18991", accessToken: "tok-2" });
    expect(clearServer).toHaveBeenCalledWith("http://127.0.0.1:18990");

    store.getState().disconnect();
    expect(clearServer).toHaveBeenCalledWith("http://127.0.0.1:18991");
    store.getState().dispose();
  });
});
