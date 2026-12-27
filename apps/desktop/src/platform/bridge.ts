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

const browserFallbackBridge: OpenSecondBridge = {
  platform: {
    getInfo: () =>
      Promise.resolve({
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
    minimize: () => Promise.resolve(),
    toggleMaximize: () => Promise.resolve(),
    close: () => Promise.resolve(),
    syncTheme: () => Promise.resolve(),
    onMaximizedChange: () => () => undefined,
    setCloseToTray: () => Promise.resolve(),
    setTitleBarHeight: () => Promise.resolve(),
    onCloseToTray: () => () => undefined,
  },
  credentials: {
    getSession: (serverUrl) => Promise.resolve(memorySessions.get(cacheServerKey(serverUrl)) ?? null),
    setSession: (session) => {
      memorySessions.set(cacheServerKey(session.serverUrl), session);
      return Promise.resolve();
    },
    clearSession: (serverUrl) => {
      const key = cacheServerKey(serverUrl);
      memorySessions.delete(key);
      workspaceSnapshots.delete(key);
      for (const roomKey of Array.from(roomSnapshots.keys())) {
        if (roomKey.startsWith(`${key}::`)) roomSnapshots.delete(roomKey);
      }
      return Promise.resolve();
    },
    listServers: () => Promise.resolve(Array.from(memorySessions.keys())),
    getLastServer: () => Promise.resolve(memoryLastServer),
    setLastServer: (serverUrl) => {
      memoryLastServer = serverUrl === null ? null : cacheServerKey(serverUrl);
      return Promise.resolve();
    },
  },
  hut: {
    status: (): Promise<HutStatusSnapshot> =>
      Promise.resolve({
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
      Promise.resolve(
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
    pick: () => Promise.resolve([]),
    readPicked: () => Promise.resolve(null),
    saveFile: (req: SaveFileRequest) => {
      if (typeof document !== "undefined") {
        const href = req.dataUrl ?? `data:${req.mimeType ?? "text/plain"};charset=utf-8,${encodeURIComponent(req.text ?? "")}`;
        const a = document.createElement("a");
        a.href = href;
        a.download = req.name;
        a.rel = "noopener noreferrer";
        a.click();
      }
      return Promise.resolve({ saved: true, path: req.name });
    },
    exportHtmlToPdf: () =>
      Promise.resolve({
        saved: false,
        error: "PDF export requires the desktop runtime. Export as HTML and print to PDF from your browser.",
      }),
    revealPath: () => Promise.resolve(false),
    decodeHeic: () => Promise.resolve({ ok: false, reason: "HEIC decoding requires the desktop runtime." }),
  },
  shell: {
    openExternal: (rawUrl) => {
      try {
        const parsed = new URL(rawUrl);
        if (parsed.protocol === "https:" || parsed.protocol === "http:" || parsed.protocol === "mailto:") {
          window.open(parsed.toString(), "_blank", "noopener,noreferrer");
          return Promise.resolve(true);
        }
      } catch {
        return Promise.resolve(false);
      }
      return Promise.resolve(false);
    },
    notify: () => Promise.resolve(),
    setBadge: () => Promise.resolve(),
    requestMicrophone: () => Promise.resolve("granted"),
  },
  updater: {
    getStatus: () =>
      Promise.resolve({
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
    onStatus: () => () => undefined,
  },
  deepLink: {
    getPending: () => Promise.resolve(null),
    onOpen: () => () => undefined,
  },
  menu: {
    onAction: () => () => undefined,
    syncState: () => Promise.resolve(),
  },
  lock: {
    getStatus: () => Promise.resolve({ ...previewLockSnapshot, ...loadFallbackLockPrefs() }),
    updatePrefs: (patch) => {
      const nextPrefs: LockPrefs = {
        ...loadFallbackLockPrefs(),
        ...patch,
      };
      saveFallbackLockPrefs(nextPrefs);
      return Promise.resolve(setPreviewLock({ ...previewLockSnapshot, ...nextPrefs }));
    },
    lockNow: () => Promise.resolve(setPreviewLock({ ...previewLockSnapshot, locked: true, covered: true, couldntAsk: false })),
    unlock: () =>
      Promise.resolve(setPreviewLock({ ...previewLockSnapshot, locked: false, covered: false, couldntAsk: false, unlocking: false })),
    onChange: (listener) => {
      lockListeners.add(listener);
      return () => lockListeners.delete(listener);
    },
  },
  account: {
    getStatus: () => Promise.resolve({ ...previewAccountState }),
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
      return Promise.resolve(next);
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
      return Promise.resolve(next);
    },
    cancelSignIn: () => {
      const next = emitAccountState({
        ...previewAccountState,
        phase: previewAccountState.activeAccount ? "signed_in" : "signed_out",
        signIn: null,
      });
      return Promise.resolve(next);
    },
    switchAccount: (key) => {
      const target = previewAccountState.accounts.find((a) => a.key === key) ?? previewAccountState.activeAccount;
      const next = emitAccountState({
        ...previewAccountState,
        activeAccount: target ?? null,
        phase: target ? "signed_in" : "signed_out",
      });
      return Promise.resolve(next);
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
      return Promise.resolve(next);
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
    listMachines: () => Promise.resolve([...(previewAccountState.machines ?? [])]),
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
      return Promise.resolve(machine);
    },
    unlinkMachine: (machineId) => {
      emitAccountState({
        ...previewAccountState,
        machines: (previewAccountState.machines ?? []).filter((m) => m.id !== machineId),
      });
      return Promise.resolve();
    },
    getAccessToken: () => Promise.resolve(null),
    onChange: (listener) => {
      accountListeners.add(listener);
      return () => accountListeners.delete(listener);
    },
  },
  cache: {
    readWorkspace: (serverUrl) => Promise.resolve(workspaceSnapshots.get(cacheServerKey(serverUrl)) ?? null),
    writeWorkspace: (snapshot) => {
      workspaceSnapshots.set(cacheServerKey(snapshot.serverUrl), snapshot);
      return Promise.resolve();
    },
    readRoom: (serverUrl, roomId) => Promise.resolve(roomSnapshots.get(`${cacheServerKey(serverUrl)}::${roomId}`) ?? null),
    writeRoom: (snapshot) => {
      roomSnapshots.set(`${cacheServerKey(snapshot.serverUrl)}::${snapshot.roomId}`, snapshot);
      return Promise.resolve();
    },
    clearServer: (serverUrl) => {
      const key = cacheServerKey(serverUrl);
      workspaceSnapshots.delete(key);
      for (const roomKey of Array.from(roomSnapshots.keys())) {
        if (roomKey.startsWith(`${key}::`)) roomSnapshots.delete(roomKey);
      }
      return Promise.resolve();
    },
    clearAll: () => {
      workspaceSnapshots.clear();
      roomSnapshots.clear();
      return Promise.resolve();
    },
  },
  mirror: {
    hydrateColdState: () => Promise.resolve(null),
    listRoomMessages: () => Promise.resolve([]),
    getRoom: () => Promise.resolve(null),
    applySyncEnvelope: () => Promise.resolve(null),
    ingestLegacyState: () => Promise.resolve(false),
    upsertRoomMessages: () => Promise.resolve(false),
    searchMessages: () => Promise.resolve([]),
    clearServer: () => Promise.resolve(),
    clearAll: () => Promise.resolve(),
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
