import {
  app,
  BrowserWindow,
  Menu,
  nativeImage,
  nativeTheme,
  powerMonitor,
  protocol,
  safeStorage,
  session,
  shell,
  systemPreferences,
  Tray,
  type BrowserWindowConstructorOptions,
  type MenuItemConstructorOptions,
} from "electron";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { IPC_CHANNELS, type MenuAction, type MenuSyncState } from "../src/shared/ipc.ts";
import { APP_CONTENT_SECURITY_POLICY, HTML_PREVIEW_SCHEME, isAppRequestAllowed, isHtmlPreviewUrl } from "../src/shared/netPolicy.ts";
import { preferredRelayUrl, SEALED_HOME_SCHEME } from "../src/shared/sealedHome.ts";
import { AccountAuthManager, AccountVault, resolveAccountConfig } from "./accountAuth.ts";
import { createRequire } from "node:module";
import { CredentialStore, vaultStorage } from "./credentials.ts";
import { detectLocalClaudeBinary, resolveUserShellPath } from "./claudeCli.ts";
import { extractDeepLinkFromArgv, isOAuthCallbackDeepLink, normalizeDeepLinkUrl } from "./deepLink.ts";
import { HtmlPreviewStore, handleHtmlPreviewRequest } from "./htmlPreview.ts";
import {
  fetchLoopbackProber,
  findServerBinary,
  RunnerSidecar,
  LEGACY_RUNNER_NAMES,
  nodeProcessRunner,
  nodeSidecarFs,
  resolveRunnerPaths,
  shouldAutoStartLocalServer,
} from "./runnerSidecar.ts";
import { normalizeExternalUrl, registerIpcHandlers } from "./ipc.ts";
import { AppLockController, createElectronLockBackend } from "./lock.ts";
import { SnapshotCacheStore } from "./snapshotCache.ts";
import { parseReleaseTag, UpdaterManager } from "./updater.ts";
import { safeStorageNameAfter } from "./safeStorageName.ts";
import { migrateLegacyUserData } from "./userDataMigration.ts";

let mainWindow: BrowserWindow | null = null;
let tray: Tray | null = null;
let currentBgColor = nativeTheme.shouldUseDarkColors ? "#121110" : "#FFFFFF";
let pendingDeepLink: string | null = null;
let rendererDeepLinkReady = false;
let isQuitting = false;
let closeToTray = false;
let menuState: MenuSyncState = { sidebarOpen: true, emberName: null };
let appLock: AppLockController | null = null;
let accountAuth: AccountAuthManager | null = null;
const htmlPreviewStore = new HtmlPreviewStore();

protocol.registerSchemesAsPrivileged([
  {
    scheme: HTML_PREVIEW_SCHEME,
    privileges: {
      standard: true,
      secure: true,
      supportFetchAPI: false,
      corsEnabled: false,
      bypassCSP: false,
    },
  },
  // A sealed Home (`opensecond-home://<machine id>`): the app's API calls, event streams, uploads and downloads, which the
  // main process carries over the Home's encrypted relay session or a direct route.
  {
    scheme: SEALED_HOME_SCHEME,
    privileges: {
      standard: true,
      secure: true,
      supportFetchAPI: true,
      corsEnabled: true,
      stream: true,
      bypassCSP: false,
    },
  },
]);

function safeFrameUrl(frame: { url?: string } | null | undefined): string {
  if (!frame) return "";
  try {
    return typeof frame.url === "string" ? frame.url : "";
  } catch {
    return "";
  }
}

function windowPrefsPath(): string {
  return path.join(app.getPath("userData"), "window-prefs.json");
}

function loadCloseToTrayPref(): boolean {
  try {
    const raw = fs.readFileSync(windowPrefsPath(), "utf8");
    return Boolean((JSON.parse(raw) as { closeToTray?: boolean }).closeToTray);
  } catch {
    return false;
  }
}

function saveCloseToTrayPref(enabled: boolean): void {
  try {
    fs.mkdirSync(app.getPath("userData"), { recursive: true });
    fs.writeFileSync(windowPrefsPath(), JSON.stringify({ closeToTray: enabled }), "utf8");
  } catch {
    // Non-fatal preference write failure
  }
}

/** The tray picture: on macOS the eclipse as an 18 pt template image (with its @2x), elsewhere the obsidian tile. */
function resolveTrayIconPath(): string | null {
  const name = process.platform === "darwin" ? "trayTemplate.png" : "face.png";
  const candidates = [
    path.join(process.resourcesPath ?? "", "build", name),
    path.resolve(__dirname, "../../build", name),
    path.resolve(__dirname, "../build", name),
  ];
  return candidates.find((candidate) => candidate && fs.existsSync(candidate)) ?? null;
}

function showOrCreateMainWindow(): BrowserWindow {
  if (!mainWindow || mainWindow.isDestroyed()) {
    return createMainWindow();
  }
  if (mainWindow.isMinimized()) mainWindow.restore();
  if (!mainWindow.isVisible()) mainWindow.show();
  mainWindow.focus();
  return mainWindow;
}

function dispatchDeepLink(url: string): void {
  const normalized = normalizeDeepLinkUrl(url);
  if (!normalized) return;
  if (isOAuthCallbackDeepLink(normalized) && accountAuth) {
    accountAuth.handleOAuthCallback(normalized).catch(() => undefined);
    showOrCreateMainWindow();
    return;
  }
  if (rendererDeepLinkReady && mainWindow && !mainWindow.isDestroyed() && !mainWindow.webContents.isLoadingMainFrame()) {
    showOrCreateMainWindow();
    mainWindow.webContents.send(IPC_CHANNELS.DEEPLINK_ON_OPEN, normalized);
    return;
  }
  pendingDeepLink = normalized;
  if (app.isReady() && mainWindow && !mainWindow.isDestroyed()) {
    showOrCreateMainWindow();
  }
}

function sendMenuAction(action: MenuAction): void {
  const win = mainWindow && !mainWindow.isDestroyed() ? mainWindow : showOrCreateMainWindow();
  win.webContents.send(IPC_CHANNELS.MENU_ON_ACTION, action);
}

const runnerPaths = resolveRunnerPaths(process.platform, app.getPath("home"), process.env);
/** Where the hut kept its data before the rename (Emberhut is now OpenSecond): moved once, on its first start. */
const legacyRunnerPaths = resolveRunnerPaths(process.platform, app.getPath("home"), process.env, LEGACY_RUNNER_NAMES);

/** Joining a Home is its own chunk (scripts/build-electron.ts), loaded the first time someone joins. */
let workerJoin: typeof import("./workerJoin.ts") | null = null;
function loadWorkerJoin(): typeof import("./workerJoin.ts") {
  workerJoin ??= createRequire(__filename)(path.join(__dirname, "worker-join.cjs")) as typeof import("./workerJoin.ts");
  return workerJoin;
}
/** The sealed Homes are their own chunk too (scripts/build-electron.ts), loaded the first time the app opens one. */
let sealedHomesModule: typeof import("./sealedHomes.ts") | null = null;
let sealedHomes: import("./sealedHomes.ts").SealedHomes | null = null;
function loadSealedHomes(): { module: typeof import("./sealedHomes.ts"); homes: import("./sealedHomes.ts").SealedHomes } {
  sealedHomesModule ??= createRequire(__filename)(path.join(__dirname, "sealed-homes.cjs")) as typeof import("./sealedHomes.ts");
  sealedHomes ??= new sealedHomesModule.SealedHomes({
    storage: vaultStorage(credentials),
    resolveRelayUrl: async (machineId) => {
      if (!accountAuth) return null;
      const machines = await accountAuth.listMachines().catch(() => null);
      const found = machines?.find((m) => m.id === machineId);
      return found ? preferredRelayUrl(found) || null : null;
    },
  });
  return { module: sealedHomesModule, homes: sealedHomes };
}
/** The local SQLite mirror lives in its own chunk (scripts/build-electron.ts), loaded on first mirror IPC call. */
let mirrorHostModule: typeof import("./mirrorCache.ts") | null = null;
let mirrorHost: import("./mirrorCache.ts").DesktopMirrorHost | null = null;
function loadMirrorHost(): { module: typeof import("./mirrorCache.ts"); host: import("./mirrorCache.ts").DesktopMirrorHost } {
  mirrorHostModule ??= createRequire(__filename)(path.join(__dirname, "mirror-cache.cjs")) as typeof import("./mirrorCache.ts");
  mirrorHost ??= new mirrorHostModule.DesktopMirrorHost(path.join(app.getPath("userData"), "mirror"));
  return { module: mirrorHostModule, host: mirrorHost };
}
let mediaCacheDispatch: ((channel: import("./mediaCache.ts").MediaCacheIpcChannel, rawReq: unknown) => unknown) | null = null;
const serverBinary = findServerBinary({
  platform: process.platform,
  exePath: process.execPath,
  resourcesPath: process.resourcesPath,
  env: process.env,
  isExecutableFile: nodeSidecarFs.isExecutableFile,
});

const runnerSidecar = new RunnerSidecar({
  platform: process.platform,
  paths: runnerPaths,
  legacyPaths: legacyRunnerPaths,
  binaryPath: serverBinary,
  runner: nodeProcessRunner,
  prober: fetchLoopbackProber,
  fs: nodeSidecarFs,
  resolveShellPath: () => resolveUserShellPath(process.platform),
  resolveAgentCommand: (pathEnv) =>
    detectLocalClaudeBinary({
      platform: process.platform,
      homeDir: runnerPaths.homeDir,
      searchPath: pathEnv,
      shellPath: null,
    }) ?? "claude",
  onLoginItemChange: (openAtLogin) => {
    if (process.platform === "win32") {
      try {
        app.setLoginItemSettings({ openAtLogin });
      } catch {
        // Non-fatal login item update error
      }
    }
  },
});

// Preserve existing user data and sessions from the legacy package directory on first launch after rename.
const userDataDir = app.getPath("userData");
const userDataMigration = migrateLegacyUserData({
  appDataDir: app.getPath("appData"),
  currentUserDataDir: userDataDir,
});
// A data folder from before the rename keeps the app name its vaults' key is stored under (safeStorageName.ts). The
// name is set before the app is ready, when safeStorage takes it; the data folder stays the current one.
const safeStorageName = process.platform === "win32" ? null : safeStorageNameAfter(userDataMigration, app.getPath("appData"), userDataDir);
if (safeStorageName !== null) {
  app.setName(safeStorageName);
  app.setPath("userData", userDataDir);
}

const credentials = new CredentialStore(path.join(userDataDir, "sessions.vault.json"), {
  isAvailable: () => safeStorage.isEncryptionAvailable(),
  encrypt: (text) => safeStorage.encryptString(text),
  decrypt: (buf) => safeStorage.decryptString(buf),
});
try {
  // Sealed Homes' sessions saved under their address from before the rename move to the current one.
  credentials.adoptLegacyHomeKeys();
} catch {
  // The vault can't be written now: they stay where they are, and are looked for again on the next start
}

function buildWindowOptions(): BrowserWindowConstructorOptions {
  const preloadPath = path.join(__dirname, "../preload/index.cjs");
  const base: BrowserWindowConstructorOptions = {
    width: 1320,
    height: 860,
    minWidth: 780,
    minHeight: 560,
    show: false,
    autoHideMenuBar: process.platform !== "darwin",
    backgroundColor: currentBgColor,
    title: "OpenSecond",
    webPreferences: {
      preload: preloadPath,
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      webSecurity: true,
      spellcheck: true,
    },
  };

  if (process.platform === "darwin") {
    return {
      ...base,
      titleBarStyle: "hiddenInset",
      // Centred in the renderer's 36px top strip, level with its tabs.
      trafficLightPosition: { x: 14, y: 13 },
    };
  }

  if (process.platform === "win32") {
    return {
      ...base,
      titleBarStyle: "hidden",
      titleBarOverlay: {
        color: currentBgColor,
        symbolColor: nativeTheme.shouldUseDarkColors ? "#F7F4EE" : "#1C1917",
        height: 40,
      },
    };
  }

  return base;
}

function installAppMenu(): void {
  const emberLabel = menuState.emberName?.trim() || "Your ember";
  const sidebarLabel = menuState.sidebarOpen ? "Hide Sidebar" : "Show Sidebar";

  const viewSubmenu: MenuItemConstructorOptions[] = [
    {
      label: sidebarLabel,
      accelerator: "CommandOrControl+\\",
      click: () => sendMenuAction({ kind: "toggleSidebar" }),
    },
    { type: "separator" },
    {
      label: emberLabel,
      accelerator: "CommandOrControl+0",
      click: () => sendMenuAction({ kind: "room0" }),
    },
    { label: "Needs you", click: () => sendMenuAction({ kind: "needs" }) },
    { label: "Tasks", click: () => sendMenuAction({ kind: "tasks" }) },
    { label: "Huts", click: () => sendMenuAction({ kind: "machines" }) },
    { type: "separator" },
    { label: "Back", accelerator: "CommandOrControl+[", click: () => sendMenuAction({ kind: "back" }) },
    { label: "Search…", accelerator: "CommandOrControl+K", click: () => sendMenuAction({ kind: "spotlight" }) },
  ];

  if (!app.isPackaged) {
    viewSubmenu.push({ type: "separator" }, { role: "reload" }, { role: "toggleDevTools" });
  }
  viewSubmenu.push({ type: "separator" }, { role: "togglefullscreen" });

  const template: MenuItemConstructorOptions[] = [];

  if (process.platform === "darwin") {
    template.push({
      label: "OpenSecond",
      submenu: [
        { label: "About OpenSecond", click: () => sendMenuAction({ kind: "about" }) },
        {
          label: "Check for Updates…",
          click: () => sendMenuAction({ kind: "checkUpdates" }),
        },
        { type: "separator" },
        {
          label: "Settings…",
          accelerator: "CommandOrControl+,",
          click: () => sendMenuAction({ kind: "settings" }),
        },
        {
          label: "Lock OpenSecond",
          accelerator: "CommandOrControl+Shift+L",
          click: () => {
            appLock?.lockNow();
          },
        },
        { type: "separator" },
        { role: "services" },
        { type: "separator" },
        { role: "hide" },
        { role: "hideOthers" },
        { role: "unhide" },
        { type: "separator" },
        {
          label: "Quit OpenSecond",
          accelerator: "Command+Q",
          click: () => {
            isQuitting = true;
            app.quit();
          },
        },
      ],
    });
  }

  template.push(
    {
      label: "File",
      submenu: [
        {
          label: "New Window",
          accelerator: "CommandOrControl+N",
          click: () => sendMenuAction({ kind: "newWindow" }),
        },
        {
          label: "Quick Note",
          accelerator: "CommandOrControl+Shift+N",
          click: () => sendMenuAction({ kind: "quickNote" }),
        },
        {
          label: "Diary",
          accelerator: "CommandOrControl+Shift+D",
          click: () => sendMenuAction({ kind: "diary" }),
        },
        {
          label: "Calendar",
          accelerator: "CommandOrControl+Shift+Y",
          click: () => sendMenuAction({ kind: "calendar" }),
        },
        { type: "separator" },
        ...(process.platform !== "darwin"
          ? [
              {
                label: "Lock OpenSecond",
                accelerator: "CommandOrControl+Shift+L",
                click: () => {
                  appLock?.lockNow();
                },
              },
              { type: "separator" as const },
            ]
          : []),
        // On the Mac, ⌘W closes the room strip's active tab (a docked task, or a task opened from the strip; never the
        // task itself) and only then the window, which the renderer asks for when there is no tab to close.
        ...(process.platform === "darwin"
          ? [{ label: "Close Tab", accelerator: "Command+W", click: () => sendMenuAction({ kind: "closeTab" }) }]
          : [{ role: "quit" as const }]),
      ],
    },
    {
      label: "Edit",
      submenu: [
        { role: "undo" },
        { role: "redo" },
        { type: "separator" },
        { role: "cut" },
        { role: "copy" },
        { role: "paste" },
        { role: "delete" },
        { role: "selectAll" },
      ],
    },
    {
      label: "View",
      submenu: viewSubmenu,
    },
    {
      label: "Task",
      submenu: [
        { label: "Main Action", accelerator: "CommandOrControl+D", click: () => sendMenuAction({ kind: "taskMainAction" }) },
        { label: "Not Now", accelerator: "CommandOrControl+L", click: () => sendMenuAction({ kind: "taskNotNow" }) },
        {
          label: "Archive",
          accelerator: process.platform === "darwin" ? "Control+Command+A" : "Control+Alt+A",
          click: () => sendMenuAction({ kind: "taskArchive" }),
        },
        { type: "separator" },
        { label: "Back", click: () => sendMenuAction({ kind: "back" }) },
      ],
    },
    {
      label: "Window",
      submenu: [
        { role: "minimize" },
        { role: "zoom" },
        { type: "separator" },
        { role: "front" },
        { type: "separator" },
        { label: "Your Tasks", accelerator: "CommandOrControl+Shift+T", click: () => sendMenuAction({ kind: "tasks" }) },
      ],
    },
    {
      label: "Help",
      submenu: [
        ...(process.platform !== "darwin"
          ? [
              { label: "About OpenSecond", click: () => sendMenuAction({ kind: "about" }) },
              { label: "Check for Updates…", click: () => sendMenuAction({ kind: "checkUpdates" }) },
              { label: "Settings…", accelerator: "CommandOrControl+,", click: () => sendMenuAction({ kind: "settings" }) },
              { type: "separator" as const },
            ]
          : []),
        {
          label: "OpenSecond Help",
          click: () => {
            shell.openExternal("https://opensecond.ai").catch(() => undefined);
          },
        },
        {
          label: "Use your ember from the terminal",
          click: () => {
            shell.openExternal("https://github.com/opensecond/opensecond/blob/main/docs/cli.md").catch(() => undefined);
          },
        },
      ],
    },
  );
  Menu.setApplicationMenu(Menu.buildFromTemplate(template));
}

function ensureTray(): void {
  if (tray) return;
  const iconPath = resolveTrayIconPath();
  if (!iconPath) return;
  try {
    // macOS loads trayTemplate.png at 18 pt and its @2x itself; resizing would blur the gap in the mark.
    const img =
      process.platform === "darwin"
        ? nativeImage.createFromPath(iconPath)
        : nativeImage.createFromPath(iconPath).resize({ width: 18, height: 18, quality: "best" });
    if (process.platform === "darwin") {
      img.setTemplateImage(true);
    }
    tray = new Tray(img);
    tray.setToolTip("OpenSecond");
    tray.setContextMenu(
      Menu.buildFromTemplate([
        {
          label: "Show OpenSecond",
          click: () => {
            showOrCreateMainWindow();
          },
        },
        { label: "Quick Note", click: () => sendMenuAction({ kind: "quickNote" }) },
        { label: "Needs You", click: () => sendMenuAction({ kind: "needs" }) },
        {
          label: "Lock OpenSecond",
          click: () => {
            appLock?.lockNow();
          },
        },
        { type: "separator" },
        {
          label: "Quit OpenSecond",
          click: () => {
            isQuitting = true;
            app.quit();
          },
        },
      ]),
    );
    tray.on("click", () => {
      if (mainWindow && !mainWindow.isDestroyed() && mainWindow.isVisible() && mainWindow.isFocused()) {
        mainWindow.hide();
      } else {
        showOrCreateMainWindow();
      }
    });
  } catch {
    tray = null;
  }
}

function createMainWindow(): BrowserWindow {
  rendererDeepLinkReady = false;
  const win = new BrowserWindow(buildWindowOptions());
  mainWindow = win;

  win.once("ready-to-show", () => {
    win.show();
  });

  win.on("close", (event) => {
    if (!isQuitting && closeToTray) {
      event.preventDefault();
      win.hide();
      win.webContents.send(IPC_CHANNELS.WINDOW_ON_CLOSE_TO_TRAY);
    }
  });

  win.webContents.on("did-start-loading", () => {
    rendererDeepLinkReady = false;
  });

  win.on("maximize", () => {
    win.webContents.send(IPC_CHANNELS.WINDOW_ON_MAXIMIZED, true);
  });

  win.on("unmaximize", () => {
    win.webContents.send(IPC_CHANNELS.WINDOW_ON_MAXIMIZED, false);
  });

  win.on("closed", () => {
    if (mainWindow === win) {
      rendererDeepLinkReady = false;
      htmlPreviewStore.clear();
      mainWindow = null;
    }
  });

  win.on("hide", () => {
    appLock?.onWindowHidden();
  });
  win.on("minimize", () => {
    appLock?.onWindowHidden();
  });
  win.on("show", () => {
    appLock?.onWindowShown();
  });
  win.on("restore", () => {
    appLock?.onWindowShown();
  });
  win.on("focus", () => {
    appLock?.onWindowShown();
  });

  // Restrict external navigation inside the single BrowserWindow.
  win.webContents.setWindowOpenHandler(({ url }) => {
    const safe = normalizeExternalUrl(url);
    if (safe) shell.openExternal(safe).catch(() => undefined);
    return { action: "deny" };
  });

  win.webContents.on("will-frame-navigate", (details) => {
    if (details.isMainFrame) return;
    if (isHtmlPreviewUrl(safeFrameUrl(details.frame)) && !isHtmlPreviewUrl(details.url)) {
      details.preventDefault();
    }
  });

  win.webContents.on("will-navigate", (event, url) => {
    const devOrigin = process.env.VITE_DEV_SERVER_URL;
    if (devOrigin && url.startsWith(devOrigin)) return;
    if (url.startsWith("file://")) return;
    event.preventDefault();
    const safe = normalizeExternalUrl(url);
    if (safe) shell.openExternal(safe).catch(() => undefined);
  });

  const devUrl = process.env.VITE_DEV_SERVER_URL;
  if (devUrl) {
    win.loadURL(devUrl).catch(() => undefined);
  } else {
    const indexHtml = path.join(__dirname, "../renderer/index.html");
    win.loadFile(indexHtml).catch(() => undefined);
  }

  return win;
}

const initialLink = extractDeepLinkFromArgv(process.argv);
if (initialLink) pendingDeepLink = initialLink;

const gotSingleInstance = app.requestSingleInstanceLock();
if (!gotSingleInstance) {
  app.quit();
} else {
  app.on("open-url", (event, url) => {
    event.preventDefault();
    dispatchDeepLink(url);
    if (app.isReady() && (!mainWindow || mainWindow.isDestroyed())) {
      if (
        shouldAutoStartLocalServer({
          hasBinary: Boolean(serverBinary),
          savedServerUrls: credentials.listServers(),
          env: process.env,
        })
      ) {
        runnerSidecar.start().catch(() => undefined);
      }

      createMainWindow();
    }
  });

  app.on("second-instance", (_event, argv) => {
    showOrCreateMainWindow();
    const deep = extractDeepLinkFromArgv(argv);
    if (deep) dispatchDeepLink(deep);
  });

  app
    .whenReady()
    .then(() => {
      closeToTray = loadCloseToTrayPref();
      try {
        app.setAsDefaultProtocolClient("opensecond");
      } catch {
        // Ignore if not packaged
      }
      installAppMenu();
      ensureTray();

      const devOrigin = process.env.VITE_DEV_SERVER_URL?.replace(/\/+$/, "");
      const isAppOriginUrl = (rawUrl: string): boolean => {
        if (rawUrl.startsWith("file://")) return true;
        if (devOrigin && rawUrl.startsWith(devOrigin)) return true;
        return false;
      };

      session.defaultSession.protocol.handle(HTML_PREVIEW_SCHEME, (request) => {
        return handleHtmlPreviewRequest(htmlPreviewStore, request);
      });

      session.defaultSession.protocol.handle(SEALED_HOME_SCHEME, (request) => {
        const { module, homes } = loadSealedHomes();
        return module.handleHomeRequest(homes, request);
      });

      const allowedPermissions = new Set(["media", "notifications", "clipboard-sanitized-write", "fullscreen"]);
      session.defaultSession.setPermissionRequestHandler((webContents, permission, callback, details) => {
        const requesterUrl = details?.requestingUrl || webContents.getURL();
        const isMain = mainWindow && !mainWindow.isDestroyed() && webContents.id === mainWindow.webContents.id;
        callback(Boolean(isMain && isAppOriginUrl(requesterUrl) && allowedPermissions.has(permission)));
      });
      session.defaultSession.setPermissionCheckHandler((webContents, permission, requestingOrigin) => {
        const isMain = !webContents || (mainWindow && !mainWindow.isDestroyed() && webContents.id === mainWindow.webContents.id);
        return Boolean(isMain && isAppOriginUrl(requestingOrigin || webContents?.getURL() || "") && allowedPermissions.has(permission));
      });

      // The CSP takes plain http and ws (a hut on a LAN or private mesh address has no certificate);
      // this keeps that plain traffic from the app window to loopback, private and local hosts,
      // and ensures isolated HTML preview subframes cannot initiate external network requests.
      session.defaultSession.webRequest.onBeforeRequest((details, callback) => {
        const isMainWebContents =
          details.webContentsId != null && mainWindow && !mainWindow.isDestroyed() && details.webContentsId === mainWindow.webContents.id;
        if (isMainWebContents && isHtmlPreviewUrl(safeFrameUrl(details.frame))) {
          const allowSubframeSwitch = details.resourceType === "subFrame" && isHtmlPreviewUrl(details.url);
          const allowInlineMedia = details.url.startsWith("data:") || details.url.startsWith("blob:");
          callback({ cancel: !(allowSubframeSwitch || allowInlineMedia) });
          return;
        }
        callback({ cancel: Boolean(isMainWebContents && !isAppRequestAllowed(details.url)) });
      });

      session.defaultSession.webRequest.onHeadersReceived((details, callback) => {
        const isMainWebContents =
          details.webContentsId != null && mainWindow && !mainWindow.isDestroyed() && details.webContentsId === mainWindow.webContents.id;

        if (details.resourceType === "mainFrame" && isAppOriginUrl(details.url)) {
          callback({
            responseHeaders: {
              ...details.responseHeaders,
              "Content-Security-Policy": [APP_CONTENT_SECURITY_POLICY],
            },
          });
          return;
        }

        // Inject CORS headers for API requests made by our renderer against OpenSecond servers lacking CORS preflight handlers.
        if (
          isMainWebContents &&
          (details.url.startsWith("http://") || details.url.startsWith("https://")) &&
          details.resourceType !== "mainFrame" &&
          details.resourceType !== "subFrame"
        ) {
          const filtered: Record<string, string[]> = {};
          for (const [key, val] of Object.entries(details.responseHeaders ?? {})) {
            if (!key.toLowerCase().startsWith("access-control-allow-")) {
              filtered[key] = val;
            }
          }
          filtered["access-control-allow-origin"] = ["*"];
          filtered["access-control-allow-methods"] = ["GET, POST, PUT, PATCH, DELETE, OPTIONS"];
          filtered["access-control-allow-headers"] = ["Content-Type, Authorization, Accept, Cache-Control, Last-Event-ID"];
          filtered["access-control-expose-headers"] = ["Content-Type, Content-Disposition"];
          filtered["access-control-max-age"] = ["600"];

          callback({
            responseHeaders: filtered,
            ...(details.method === "OPTIONS" && details.statusCode >= 400 ? { statusLine: "HTTP/1.1 204 No Content" } : {}),
          });
          return;
        }

        callback({ responseHeaders: details.responseHeaders });
      });

      const appVersion = app.getVersion();
      let pkgBuild = 0;
      try {
        const pkgRaw = fs.readFileSync(path.resolve(__dirname, "../../package.json"), "utf8");
        const pkgJson = JSON.parse(pkgRaw) as { opensecondBuild?: unknown };
        if (typeof pkgJson.opensecondBuild === "number" && Number.isFinite(pkgJson.opensecondBuild)) {
          pkgBuild = pkgJson.opensecondBuild;
        }
      } catch {
        // Ignore optional package build number lookup
      }
      const parsedBuild = Number(process.env.OPENSECOND_BUILD) || pkgBuild || parseReleaseTag(`v${appVersion}`)?.build || 0;

      let hasDeveloperIdSignature = true;
      if (process.platform === "darwin" && app.isPackaged) {
        hasDeveloperIdSignature = false;
        try {
          const appIdx = process.execPath.indexOf(".app/");
          if (appIdx !== -1) {
            const bundlePath = process.execPath.slice(0, appIdx + 4);
            const res = spawnSync("codesign", ["-dv", "--verbose=2", bundlePath], {
              encoding: "utf8",
            });
            const output = `${res.stdout ?? ""}\n${res.stderr ?? ""}`;
            hasDeveloperIdSignature = res.status === 0 && output.includes("Authority=Developer ID Application:");
          }
        } catch {
          hasDeveloperIdSignature = false;
        }
      }

      const updater = new UpdaterManager({
        userDataDir: app.getPath("userData"),
        currentVersion: appVersion,
        currentBuild: parsedBuild,
        execPath: process.execPath,
        isPackaged: app.isPackaged,
        hasDeveloperIdSignature,
        onStatusChanged: (snapshot) => {
          if (mainWindow && !mainWindow.isDestroyed()) {
            mainWindow.webContents.send(IPC_CHANNELS.UPDATER_ON_STATUS, snapshot);
          }
        },
        onRequestQuit: () => {
          isQuitting = true;
          app.quit();
        },
      });

      const lockController = new AppLockController({
        prefsPath: path.join(app.getPath("userData"), "lock-prefs.json"),
        backend: createElectronLockBackend(process.platform, systemPreferences),
        openAtLaunch: Boolean(process.env.OPENSECOND_OPEN_UNLOCKED),
        onChange: (snapshot) => {
          if (mainWindow && !mainWindow.isDestroyed()) {
            mainWindow.webContents.send(IPC_CHANNELS.LOCK_ON_CHANGE, snapshot);
          }
        },
      });
      appLock = lockController;

      powerMonitor.on("lock-screen", () => {
        lockController.onSystemSleepOrScreenLock();
      });
      powerMonitor.on("suspend", () => {
        lockController.onSystemSleepOrScreenLock();
      });
      setInterval(() => {
        try {
          lockController.checkSystemIdle(powerMonitor.getSystemIdleTime());
        } catch {
          // Ignore idle check error on unsupported environment
        }
      }, 15_000).unref();

      const cipherBackend = {
        isAvailable: () => safeStorage.isEncryptionAvailable(),
        encrypt: (text: string) => safeStorage.encryptString(text),
        decrypt: (buf: Buffer) => safeStorage.decryptString(buf),
      };
      const accountManager = new AccountAuthManager({
        vault: new AccountVault(path.join(app.getPath("userData"), "accounts.vault.json"), cipherBackend),
        defaultConfig: resolveAccountConfig(process.env),
        openExternal: async (targetUrl) => {
          const safe = normalizeExternalUrl(targetUrl);
          if (!safe) return false;
          await shell.openExternal(safe);
          return true;
        },
        onChange: (snapshot) => {
          if (snapshot.machines && sealedHomes) {
            for (const machine of snapshot.machines) {
              sealedHomes.syncMachineRelay(machine).catch(() => undefined);
            }
          }
          if (mainWindow && !mainWindow.isDestroyed()) {
            mainWindow.webContents.send(IPC_CHANNELS.ACCOUNT_ON_CHANGE, snapshot);
          }
        },
      });
      accountAuth = accountManager;

      const snapshotCache = new SnapshotCacheStore(path.join(app.getPath("userData"), "offline-cache"));

      registerIpcHandlers({
        getWindow: () => mainWindow,
        appVersion,
        credentials,
        hut: runnerSidecar,
        updater,
        lock: lockController,
        accountAuth: accountManager,
        joinHome: (home, token) =>
          loadWorkerJoin().joinThisComputer({
            home,
            token,
            machineKeyPath: runnerPaths.machineKeyPath,
            version: appVersion,
            userDataDir: app.getPath("userData"),
            homeDir: app.getPath("home"),
            exePath: process.execPath,
            resourcesPath: process.resourcesPath,
            isExecutableFile: nodeSidecarFs.isExecutableFile,
          }),
        snapshotCache,
        mirrorIpc: (channel, rawReq) => {
          const { module, host } = loadMirrorHost();
          return module.handleMirrorIpc(host, channel, rawReq);
        },
        mediaCacheIpc: (channel, rawReq) => {
          if (!mediaCacheDispatch) {
            const mod = createRequire(__filename)(path.join(__dirname, "media-cache.cjs")) as typeof import("./mediaCache.ts");
            const host = new mod.DesktopMediaCacheHost(path.join(app.getPath("userData"), "media-cache"));
            mediaCacheDispatch = (ch, req) => mod.handleMediaCacheIpc(host, ch, req);
          }
          return mediaCacheDispatch(channel, rawReq);
        },
        htmlPreview: htmlPreviewStore,
        sealedHomes: () => loadSealedHomes().homes,
        consumePendingDeepLink: () => {
          rendererDeepLinkReady = true;
          const link = pendingDeepLink;
          pendingDeepLink = null;
          return link;
        },
        onSetCloseToTray: (enabled) => {
          closeToTray = Boolean(enabled);
          saveCloseToTrayPref(closeToTray);
        },
        onNotificationClick: (deepLink) => {
          showOrCreateMainWindow();
          if (deepLink) {
            dispatchDeepLink(deepLink);
          }
        },
        onSetBadge: (count) => {
          try {
            app.setBadgeCount(count);
          } catch {
            // Ignored on platforms lacking badge support
          }
          if (process.platform === "darwin" && app.dock) {
            app.dock.setBadge(count > 0 ? String(count) : "");
          }
        },
        onSyncMenuState: (next) => {
          menuState = next;
          installAppMenu();
        },
        onSyncWindowTheme: (scheme, backgroundHex) => {
          currentBgColor = backgroundHex;
          nativeTheme.themeSource = scheme;
          if (mainWindow && !mainWindow.isDestroyed()) {
            mainWindow.setBackgroundColor(backgroundHex);
            if (process.platform === "win32" && typeof mainWindow.setTitleBarOverlay === "function") {
              mainWindow.setTitleBarOverlay({
                color: backgroundHex,
                symbolColor: scheme === "dark" ? "#F7F4EE" : "#1C1917",
                height: 40,
              });
            }
          }
        },
      });

      if (
        shouldAutoStartLocalServer({
          hasBinary: Boolean(serverBinary),
          savedServerUrls: credentials.listServers(),
          env: process.env,
        })
      ) {
        runnerSidecar.start().catch(() => undefined);
      }

      createMainWindow();

      setTimeout(() => {
        updater.checkNow().catch(() => undefined);
      }, 5_000);
      setInterval(
        () => {
          updater.checkNow().catch(() => undefined);
        },
        24 * 60 * 60 * 1000,
      ).unref();

      app.on("activate", () => {
        showOrCreateMainWindow();
      });
    })
    .catch(() => {
      app.quit();
    });

  app.on("window-all-closed", () => {
    if (process.platform !== "darwin" && !closeToTray) {
      app.quit();
    }
  });

  app.on("before-quit", () => {
    isQuitting = true;
    htmlPreviewStore.clear();
    accountAuth?.dispose();
    sealedHomes?.close();
    try {
      mirrorHost?.closeAll();
    } catch {
      // Ignore SQLite close errors during app quit
    }
    runnerSidecar.letGoOnQuit();
  });
}
