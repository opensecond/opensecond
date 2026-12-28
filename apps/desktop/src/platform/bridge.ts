import type {
  AccountAuthState,
  AccountLinkedMachine,
  OpenSecondBridge,
  HutKeepLit,
  HutStatusSnapshot,
  LockPrefs,
  LockSnapshot,
  SaveFileRequest,
  SessionTokens,
  SnapshotRoomData,
  SnapshotWorkspaceData,
  UpdaterStatus,
} from "@/shared/ipc.ts";

declare global {
  interface Window {
    opensecond?: OpenSecondBridge;
  }
}

const LOCK_PREFS_STORAGE_KEY = "opensecond.lockPrefs.v1";

const memorySessions = new Map<string, SessionTokens>();
let memoryLastServer: string | null = null;
const workspaceSnapshots = new Map<string, SnapshotWorkspaceData>();
const roomSnapshots = new Map<string, SnapshotRoomData>();
const lockListeners = new Set<(snapshot: LockSnapshot) => void>();
const accountListeners = new Set<(state: AccountAuthState) => void>();

let previewKeepLit: HutKeepLit = { whenClosed: false, atLogin: false };
let previewChannel: UpdaterStatus["channel"] = "alpha";

function loadFallbackLockPrefs(): LockPrefs {
  const defaults: LockPrefs = { enabled: false, lockOnHide: true, idleTimeoutMs: 300_000 };
  try {
    if (typeof localStorage === "undefined") return defaults;
    const raw = localStorage.getItem(LOCK_PREFS_STORAGE_KEY);
    if (!raw) return defaults;
    const parsed = JSON.parse(raw) as Partial<LockPrefs>;
    return {
      enabled: typeof parsed.enabled === "boolean" ? parsed.enabled : defaults.enabled,
      lockOnHide: typeof parsed.lockOnHide === "boolean" ? parsed.lockOnHide : defaults.lockOnHide,
      idleTimeoutMs:
        typeof parsed.idleTimeoutMs === "number" && parsed.idleTimeoutMs >= 10_000 ? parsed.idleTimeoutMs : defaults.idleTimeoutMs,
    };
  } catch {
    return defaults;
  }
}

function saveFallbackLockPrefs(prefs: LockPrefs): void {
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(LOCK_PREFS_STORAGE_KEY, JSON.stringify(prefs));
    }
  } catch {
    // Non-fatal browser storage error
  }
}

function makeLockSnapshot(locked: boolean): LockSnapshot {
  const prefs = loadFallbackLockPrefs();
  const isMac = typeof navigator !== "undefined" && /Mac/i.test(navigator.platform);
  return {
    ...prefs,
    locked,
    hidden: false,
    covered: locked,
    couldntAsk: false,
    unlocking: false,
    biometricAvailable: false,
    platformSupportsTouchId: isMac,
  };
}

let previewLockSnapshot: LockSnapshot = makeLockSnapshot(false);

function setPreviewLock(next: LockSnapshot): LockSnapshot {
  previewLockSnapshot = next;
  for (const listener of lockListeners) listener(next);
  return next;
}

let previewAccountState: AccountAuthState = {
  configured: false,
  defaultConfig: null,
  phase: "signed_out",
  activeAccount: null,
  accounts: [],
  signIn: null,
  machines: null,
  fetchingMachines: false,
  error: null,
};

function emitAccountState(next: AccountAuthState): AccountAuthState {
  previewAccountState = next;
  for (const listener of accountListeners) listener(next);
  return next;
}

function cacheServerKey(serverUrl: string): string {
  return serverUrl.trim().replace(/\/+$/, "");
}

const ok = <T>(v: T) => Promise.resolve(v);
const resolveVoid = () => ok(undefined);
const resolveNull = () => ok(null);
const resolveEmpty = () => ok([]);
const resolveFalse = () => ok(false);
const noopUnsub = () => () => undefined;

const browserFallbackBridge: OpenSecondBridge = {
  platform: {
    getInfo: () =>
      ok({
        platform: typeof navigator !== "undefined" && /Mac/i.test(navigator.platform) ? "darwin" : "linux",
        arch: "x64",
        isElectron: false,
        appVersion: "0.1.0",
        isMaximized: false,
        devToolsEnabled: Boolean(import.meta.env.DEV),
        liteUrl: (import.meta.env.VITE_OPENSECOND_LITE_URL as string | undefined)?.trim() || null,
      }),
  },
  window: {
    minimize: resolveVoid,
    toggleMaximize: resolveVoid,
    close: resolveVoid,
    syncTheme: resolveVoid,
    onMaximizedChange: noopUnsub,
    setCloseToTray: resolveVoid,
    setTitleBarHeight: resolveVoid,
    onCloseToTray: noopUnsub,
  },
  credentials: {
    getSession: (serverUrl) => ok(memorySessions.get(cacheServerKey(serverUrl)) ?? null),
    setSession: (session) => {
      memorySessions.set(cacheServerKey(session.serverUrl), session);
      return resolveVoid();
    },
    clearSession: (serverUrl) => {
      const key = cacheServerKey(serverUrl);
      memorySessions.delete(key);
      workspaceSnapshots.delete(key);
      for (const roomKey of Array.from(roomSnapshots.keys())) {
        if (roomKey.startsWith(`${key}::`)) roomSnapshots.delete(roomKey);
      }
      return resolveVoid();
    },
    listServers: () => ok(Array.from(memorySessions.keys())),
    getLastServer: () => ok(memoryLastServer),
    setLastServer: (serverUrl) => {
      memoryLastServer = serverUrl === null ? null : cacheServerKey(serverUrl);
      return resolveVoid();
    },
  },
  hut: {
    status: (): Promise<HutStatusSnapshot> =>
      ok({
        available: false,
        running: false,
        url: null,
        port: 18990,
        binaryPath: null,
        dataDir: "~/.local/share/opensecond/hut",
        logPath: "~/.local/state/opensecond/hut.log",
        keep: { ...previewKeepLit },
        error: null,
      }),
    start: () => browserFallbackBridge.hut.status(),
    pairCode: () => Promise.reject(new Error("Local hut pairing requires the Electron runtime")),
    stop: () => browserFallbackBridge.hut.status(),
    readLogs: () =>
      ok(
        [
          "[2026-12-03T06:00:00Z] INFO opensecond_server: listening on 127.0.0.1:18990",
          "[2026-12-03T06:01:12Z] INFO runner_hub: workstation-1 online (keep-alive 10s)",
          "[2026-12-03T06:14:05Z] INFO live_v3: client subscribed to room 1",
        ].join("\n"),
      ),
    setKeepLit: (keep) => {
      previewKeepLit = { ...keep };
      return browserFallbackBridge.hut.status();
    },
  },
  files: {
    pick: resolveEmpty,
    readPicked: resolveNull,
    saveFile: (req: SaveFileRequest) => {
      if (typeof document !== "undefined") {
        const href = req.dataUrl ?? `data:${req.mimeType ?? "text/plain"};charset=utf-8,${encodeURIComponent(req.text ?? "")}`;
        const a = document.createElement("a");
        a.href = href;
        a.download = req.name;
        a.rel = "noopener noreferrer";
        a.click();
      }
      return ok({ saved: true, path: req.name });
    },
    exportHtmlToPdf: () =>
      ok({
        saved: false,
        error: "PDF export requires the desktop runtime. Export as HTML and print to PDF from your browser.",
      }),
    revealPath: resolveFalse,
    decodeHeic: () => ok({ ok: false, reason: "HEIC decoding requires the desktop runtime." }),
  },
  shell: {
    openExternal: (rawUrl) => {
      try {
        const parsed = new URL(rawUrl);
        if (parsed.protocol === "https:" || parsed.protocol === "http:" || parsed.protocol === "mailto:") {
          window.open(parsed.toString(), "_blank", "noopener,noreferrer");
          return ok(true);
        }
      } catch {
        return resolveFalse();
      }
      return resolveFalse();
    },
    notify: resolveVoid,
    setBadge: resolveVoid,
    requestMicrophone: () => ok("granted"),
  },
  updater: {
    getStatus: () =>
      ok({
        channel: previewChannel,
        currentVersion: "0.1.0",
        currentBuild: 0,
        availableVersion: null,
        availableBuild: null,
        notes: null,
        downloadedPath: null,
        downloading: false,
        downloadProgress: null,
        staged: false,
        checking: false,
        supported: false,
        unsupportedReason: "Automatic updates run inside the packaged desktop app.",
        lastChecked: null,
        error: null,
      }),
    checkNow: () => browserFallbackBridge.updater.getStatus(),
    setChannel: (channel) => {
      previewChannel = channel;
      return browserFallbackBridge.updater.getStatus();
    },
    download: () => browserFallbackBridge.updater.getStatus(),
    install: () => browserFallbackBridge.updater.getStatus(),
    onStatus: noopUnsub,
  },
  deepLink: {
    getPending: resolveNull,
    onOpen: noopUnsub,
  },
  menu: {
    onAction: noopUnsub,
    syncState: resolveVoid,
  },
  lock: {
    getStatus: () => ok({ ...previewLockSnapshot, ...loadFallbackLockPrefs() }),
    updatePrefs: (patch) => {
      const nextPrefs: LockPrefs = {
        ...loadFallbackLockPrefs(),
        ...patch,
      };
      saveFallbackLockPrefs(nextPrefs);
      return ok(setPreviewLock({ ...previewLockSnapshot, ...nextPrefs }));
    },
    lockNow: () => ok(setPreviewLock({ ...previewLockSnapshot, locked: true, covered: true, couldntAsk: false })),
    unlock: () => ok(setPreviewLock({ ...previewLockSnapshot, locked: false, covered: false, couldntAsk: false, unlocking: false })),
    onChange: (listener) => {
      lockListeners.add(listener);
      return () => lockListeners.delete(listener);
    },
  },
  account: {
    getStatus: () => ok({ ...previewAccountState }),
    startDeviceGrant: (config) => {
      const next = emitAccountState({
        ...previewAccountState,
        configured: Boolean(config ?? previewAccountState.defaultConfig),
        defaultConfig: config ?? previewAccountState.defaultConfig,
        phase: "signing_in",
        signIn: {
          kind: "device_code",
          userCode: "PREV-7842",
          pageUrl: `${(config?.issuer ?? "https://opensecond.ai").replace(/\/+$/, "")}/activate`,
          expiresAt: Date.now() + 600_000,
        },
        error: null,
      });
      return ok(next);
    },
    startPkce: (config, provider) => {
      const base = (config?.issuer ?? "https://opensecond.ai").replace(/\/+$/, "");
      const pageUrl = provider ? `${base}/authorize?provider=${provider}` : `${base}/authorize`;
      const next = emitAccountState({
        ...previewAccountState,
        configured: Boolean(config ?? previewAccountState.defaultConfig),
        defaultConfig: config ?? previewAccountState.defaultConfig,
        phase: "signing_in",
        signIn: {
          kind: "pkce_window",
          ...(provider ? { provider } : {}),
          pageUrl,
        },
        error: null,
      });
      return ok(next);
    },
    cancelSignIn: () => {
      const next = emitAccountState({
        ...previewAccountState,
        phase: previewAccountState.activeAccount ? "signed_in" : "signed_out",
        signIn: null,
      });
      return ok(next);
    },
    switchAccount: (key) => {
      const target = previewAccountState.accounts.find((a) => a.key === key) ?? previewAccountState.activeAccount;
      const next = emitAccountState({
        ...previewAccountState,
        activeAccount: target ?? null,
        phase: target ? "signed_in" : "signed_out",
      });
      return ok(next);
    },
    signOut: (key) => {
      const remaining = key ? previewAccountState.accounts.filter((a) => a.key !== key) : [];
      const activeAccount =
        key && previewAccountState.activeAccount?.key !== key ? previewAccountState.activeAccount : (remaining[0] ?? null);
      const next = emitAccountState({
        ...previewAccountState,
        accounts: remaining,
        activeAccount,
        phase: activeAccount ? "signed_in" : "signed_out",
        machines: activeAccount ? previewAccountState.machines : null,
      });
      return ok(next);
    },
    deleteAccount: (key) => {
      const target = key ? previewAccountState.accounts.find((a) => a.key === key) : previewAccountState.activeAccount;
      const issuer = (target?.issuer ?? previewAccountState.defaultConfig?.issuer ?? "https://opensecond.ai").replace(/\/+$/, "");
      return browserFallbackBridge.account.signOut(key).then((state) => ({
        state,
        deletedRemotely: false,
        openedManagementUrl: `${issuer}/user`,
      }));
    },
    listMachines: () => ok([...(previewAccountState.machines ?? [])]),
    linkMachine: (signedLink) => {
      const machine: AccountLinkedMachine = {
        id: signedLink.publicKey.slice(0, 12),
        publicKey: signedLink.publicKey,
        name: signedLink.name,
        relayUrl: `wss://${signedLink.relayDomain}/v1/sealed/${signedLink.publicKey.slice(0, 12)}`,
        connected: true,
        lastSeen: Date.now(),
        linkedAt: signedLink.time,
      };
      const existing = previewAccountState.machines ?? [];
      emitAccountState({ ...previewAccountState, machines: [...existing, machine] });
      return ok(machine);
    },
    unlinkMachine: (machineId) => {
      emitAccountState({
        ...previewAccountState,
        machines: (previewAccountState.machines ?? []).filter((m) => m.id !== machineId),
      });
      return resolveVoid();
    },
    getAccessToken: resolveNull,
    onChange: (listener) => {
      accountListeners.add(listener);
      return () => accountListeners.delete(listener);
    },
  },
  cache: {
    readWorkspace: (serverUrl) => ok(workspaceSnapshots.get(cacheServerKey(serverUrl)) ?? null),
    writeWorkspace: (snapshot) => {
      workspaceSnapshots.set(cacheServerKey(snapshot.serverUrl), snapshot);
      return resolveVoid();
    },
    readRoom: (serverUrl, roomId) => ok(roomSnapshots.get(`${cacheServerKey(serverUrl)}::${roomId}`) ?? null),
    writeRoom: (snapshot) => {
      roomSnapshots.set(`${cacheServerKey(snapshot.serverUrl)}::${snapshot.roomId}`, snapshot);
      return resolveVoid();
    },
    clearServer: (serverUrl) => {
      const key = cacheServerKey(serverUrl);
      workspaceSnapshots.delete(key);
      for (const roomKey of Array.from(roomSnapshots.keys())) {
        if (roomKey.startsWith(`${key}::`)) roomSnapshots.delete(roomKey);
      }
      return resolveVoid();
    },
    clearAll: () => {
      workspaceSnapshots.clear();
      roomSnapshots.clear();
      return resolveVoid();
    },
  },
  mirror: {
    hydrateColdState: resolveNull,
    hydrateTopRooms: resolveNull,
    listRoomMessages: resolveEmpty,
    getRoom: resolveNull,
    applySyncEnvelope: resolveNull,
    ingestLegacyState: resolveFalse,
    upsertRoomMessages: resolveFalse,
    searchMessages: resolveEmpty,
    enqueueOutbox: resolveNull,
    listOutbox: resolveEmpty,
    markOutboxRetry: resolveFalse,
    removeOutbox: resolveFalse,
    clearServer: resolveVoid,
    clearAll: resolveVoid,
  },
  mediaCache: {
    get: resolveNull,
    put: resolveFalse,
    clearServer: resolveVoid,
    clearAll: resolveVoid,
  },
  // Desktop CLI probing/launching only exists in Electron; browser mode probes via the connected Hut HTTP API.
  claude: undefined,
};

/** Returns the Electron preload bridge or a safe browser fallback for Vite preview & tests. */
export function getDesktopBridge(): OpenSecondBridge {
  if (typeof window !== "undefined" && window.opensecond) {
    return window.opensecond;
  }
  return browserFallbackBridge;
}

/** True only when backed by a real Electron preload bridge with SQLite mirror IPC (false for browser fallback). */
export function isElectronMirrorBridge(bridge: OpenSecondBridge = getDesktopBridge()): boolean {
  return (
    bridge !== browserFallbackBridge &&
    typeof bridge.mirror?.ingestLegacyState === "function" &&
    typeof bridge.mirror?.upsertRoomMessages === "function"
  );
}
