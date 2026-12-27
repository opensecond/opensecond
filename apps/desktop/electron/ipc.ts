import {
  app,
  dialog,
  ipcMain,
  Notification,
  shell,
  systemPreferences,
  type BrowserWindow,
  type IpcMainInvokeEvent,
  type SaveDialogOptions,
} from "electron";
import fs from "node:fs";
import path from "node:path";
import type { MirrorChatMsg } from "@opensecond/client-sync/mappers";
import {
  IPC_CHANNELS,
  type AccountAuthState,
  type AccountDeleteResult,
  type AccountJoinHomeResult,
  type AccountLinkedMachine,
  type AccountProviderConfig,
  type AccountSignedLink,
  type ClaudeProbeOptions,
  type ExportHtmlToPdfRequest,
  type ExportHtmlToPdfResult,
  type HomeAccountPairResult,
  type HomePairRequest,
  type HtmlPreviewRegistration,
  type HutKeepLit,
  type MenuSyncState,
  type MirrorApplySyncEnvelopeRequest,
  type MirrorGetRoomRequest,
  type MirrorHydrateColdStateRequest,
  type MirrorIngestLegacyStateRequest,
  type MirrorListRoomMessagesRequest,
  type MirrorSearchMessagesRequest,
  type MirrorUpsertRoomMessagesRequest,
  type NotificationPayload,
  type PickedFile,
  type PickedFileContent,
  type SaveFileFilter,
  type SaveFileRequest,
  type SaveFileResult,
  type SessionTokens,
  type SnapshotRoomData,
  type SnapshotWorkspaceData,
  type UpdaterStatus,
} from "../src/shared/ipc.ts";
import { launchClaudeInstall, launchClaudeSignIn, probeLocalClaudeStatus, sanitizeClaudeInput } from "./claudeCli.ts";
import { isAccountSignInProvider, type AccountAuthManager } from "./accountAuth.ts";
import type { CredentialStore } from "./credentials.ts";
import { decodeHeicToPng } from "./heic.ts";
import type { HtmlPreviewStore } from "./htmlPreview.ts";
import type { RunnerSidecar } from "./runnerSidecar.ts";
import type { AppLockController } from "./lock.ts";
import { buildElectronNotificationOptions } from "./notificationIcon.ts";
import { exportHtmlToPdf } from "./pdfExport.ts";
import { isValidMirrorServerUrl, type DesktopMirrorHost } from "./mirrorCache.ts";
import type { SnapshotCacheStore } from "./snapshotCache.ts";
import type { UpdaterManager } from "./updater.ts";

const ALLOWED_EXTERNAL_PROTOCOLS = new Set(["https:", "http:", "mailto:"]);
const MAX_PICKED_FILE_BYTES = 50 * 1024 * 1024;

export function inferMimeType(filePath: string): string {
  const ext = path.extname(filePath).toLowerCase();
  switch (ext) {
    case ".png":
      return "image/png";
    case ".jpg":
    case ".jpeg":
      return "image/jpeg";
    case ".gif":
      return "image/gif";
    case ".webp":
      return "image/webp";
    case ".heic":
      return "image/heic";
    case ".heif":
      return "image/heif";
    case ".svg":
      return "image/svg+xml";
    case ".pdf":
      return "application/pdf";
    case ".html":
    case ".htm":
      return "text/html";
    case ".txt":
    case ".md":
    case ".log":
      return "text/plain";
    case ".json":
      return "application/json";
    case ".mp4":
      return "video/mp4";
    case ".webm":
      return "video/webm";
    case ".wav":
      return "audio/wav";
    default:
      return "application/octet-stream";
  }
}

/** Tracks user-selected file paths from native open dialogs and restricts IPC file reads strictly to granted paths. */
export class PickedFileRegistry {
  private readonly grantedPaths = new Set<string>();

  grant(paths: readonly string[]): void {
    for (const p of paths) {
      if (p) this.grantedPaths.add(path.resolve(p));
    }
  }

  isGranted(filePath: string): boolean {
    if (!filePath.trim()) return false;
    return this.grantedPaths.has(path.resolve(filePath));
  }

  readGranted(filePath: string): PickedFileContent {
    const resolved = path.resolve(filePath);
    if (!this.grantedPaths.has(resolved)) {
      throw new Error("File path was not granted via native picker");
    }
    const stat = fs.statSync(resolved);
    if (!stat.isFile()) {
      throw new Error("Selected path is not a regular file");
    }
    if (stat.size > MAX_PICKED_FILE_BYTES) {
      throw new Error("Selected file exceeds 50 MB limit");
    }
    const buf = fs.readFileSync(resolved);
    return {
      name: path.basename(resolved),
      mimeType: inferMimeType(resolved),
      bytes: new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength),
    };
  }
}

/** Rejects dangerous URI schemes (`javascript:`, `file:`, `data:`) before calling `shell.openExternal`. */
export function isSafeExternalUrl(raw: string): boolean {
  try {
    const url = new URL(raw.trim());
    return ALLOWED_EXTERNAL_PROTOCOLS.has(url.protocol);
  } catch {
    return false;
  }
}

export function normalizeExternalUrl(raw: string): string | null {
  if (!isSafeExternalUrl(raw)) return null;
  return new URL(raw.trim()).toString();
}

/** What the IPC handlers ask of the sealed Homes (the main process loads them on first use). */
export interface SealedHomesApi {
  /** Pairs by code over the Home's sealed relay; the session it gives, at the Home's `opensecond-home://` address. */
  pairSession(request: HomePairRequest): Promise<SessionTokens>;
  /**
   * Pairs with the account's `home` on the account, with no code, `accountToken` going to it only inside the sealed
   * session. A refusal throws an error with the Home's HTTP `status`.
   */
  pairAccountSession(home: AccountLinkedMachine, accountToken: string): Promise<SessionTokens>;
}

/** What a failed account pairing tells the app: a Home that refused 403 or 404, or never answered, takes its code instead. */
export function accountPairFailure(err: unknown): HomeAccountPairResult {
  const status = (err as { status?: unknown } | null)?.status;
  const known = typeof status === "number" ? status : null;
  return {
    ok: false,
    wantsCode: known === null || known === 403 || known === 404,
    status: known,
    message: err instanceof Error && err.message ? err.message : "Pairing with your account failed.",
  };
}

export interface IpcDependencies {
  getWindow: () => BrowserWindow | null;
  appVersion: string;
  credentials: CredentialStore;
  hut: RunnerSidecar;
  updater?: UpdaterManager;
  lock?: AppLockController;
  accountAuth?: AccountAuthManager;
  /** Runs this computer's worker `join` for a Home it was linked to as a Device. */
  joinHome?: (home: AccountLinkedMachine, token: string) => Promise<AccountJoinHomeResult>;
  snapshotCache?: SnapshotCacheStore;
  mirrorHost?: DesktopMirrorHost;
  htmlPreview?: HtmlPreviewStore;
  /** The sealed Homes, loaded on first use. */
  sealedHomes?: () => SealedHomesApi;
  onSyncWindowTheme: (scheme: "light" | "dark", backgroundHex: string) => void;
  onSetCloseToTray?: (enabled: boolean) => void;
  onNotificationClick?: (deepLink?: string) => void;
  onSetBadge?: (count: number) => void;
  consumePendingDeepLink?: () => string | null;
  onSyncMenuState?: (state: MenuSyncState) => void;
}

/** Registers validated IPC handlers for the single BrowserWindow renderer. */
export function registerIpcHandlers(deps: IpcDependencies): void {
  const pickedRegistry = new PickedFileRegistry();
  const updaterState: UpdaterStatus = {
    channel: "alpha",
    currentVersion: deps.appVersion,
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
    unsupportedReason: "Updater is unavailable in this test environment.",
    lastChecked: null,
    error: null,
  };

  ipcMain.handle(IPC_CHANNELS.PLATFORM_INFO, () => {
    const win = deps.getWindow();
    return {
      platform: process.platform,
      arch: process.arch,
      isElectron: true,
      appVersion: deps.appVersion,
      isMaximized: win?.isMaximized() ?? false,
      devToolsEnabled: process.env.OPENSECOND_DEV_TOOLS === "1",
      liteUrl: process.env.OPENSECOND_LITE_URL?.trim() || null,
    };
  });

  ipcMain.handle(IPC_CHANNELS.WINDOW_MINIMIZE, () => {
    deps.getWindow()?.minimize();
  });

  ipcMain.handle(IPC_CHANNELS.WINDOW_TOGGLE_MAXIMIZE, () => {
    const win = deps.getWindow();
    if (!win) return;
    if (win.isMaximized()) win.unmaximize();
    else win.maximize();
  });

  ipcMain.handle(IPC_CHANNELS.WINDOW_CLOSE, () => {
    deps.getWindow()?.close();
  });

  ipcMain.handle(IPC_CHANNELS.WINDOW_SET_CLOSE_TO_TRAY, (_event, enabled: unknown) => {
    deps.onSetCloseToTray?.(Boolean(enabled));
  });

  ipcMain.handle(IPC_CHANNELS.WINDOW_SET_TITLE_BAR_HEIGHT, (_event, height: unknown) => {
    const win = deps.getWindow();
    if (process.platform !== "darwin" || !win || typeof height !== "number" || !Number.isFinite(height)) return;
    // The 36px strip keeps its 13px offset (level with its tabs); a taller bar centres the 16px buttons.
    const bar = Math.min(Math.max(height, 24), 120);
    win.setWindowButtonPosition({ x: 14, y: bar > 36 ? Math.round(bar / 2 - 8) : 13 });
  });

  ipcMain.handle(IPC_CHANNELS.WINDOW_SYNC_THEME, (_event, scheme: unknown, backgroundHex: unknown) => {
    if ((scheme !== "light" && scheme !== "dark") || typeof backgroundHex !== "string") {
      throw new Error("Invalid theme synchronization arguments");
    }
    if (!/^#[0-9a-fA-F]{6}$/.test(backgroundHex)) {
      throw new Error("Invalid background hex color");
    }
    deps.onSyncWindowTheme(scheme, backgroundHex);
  });

  ipcMain.handle(IPC_CHANNELS.CREDENTIALS_GET, (_event, serverUrl: unknown) => {
    if (typeof serverUrl !== "string" || !serverUrl.trim()) {
      throw new Error("serverUrl must be a non-empty string");
    }
    return deps.credentials.getSession(serverUrl);
  });

  ipcMain.handle(IPC_CHANNELS.CREDENTIALS_SET, (_event, session: unknown) => {
    const candidate = session as Partial<SessionTokens> | null;
    if (!candidate || typeof candidate.serverUrl !== "string" || typeof candidate.accessToken !== "string") {
      throw new Error("Invalid session payload");
    }
    deps.credentials.setSession(candidate as SessionTokens);
  });

  ipcMain.handle(IPC_CHANNELS.CREDENTIALS_CLEAR, (_event, serverUrl: unknown) => {
    if (typeof serverUrl !== "string" || !serverUrl.trim()) {
      throw new Error("serverUrl must be a non-empty string");
    }
    deps.credentials.clearSession(serverUrl);
    deps.snapshotCache?.clearServer(serverUrl);
    if (deps.mirrorHost && isValidMirrorServerUrl(serverUrl)) {
      deps.mirrorHost.clearServer(serverUrl);
    }
  });

  ipcMain.handle(IPC_CHANNELS.CREDENTIALS_LIST_SERVERS, () => {
    return deps.credentials.listServers();
  });

  ipcMain.handle(IPC_CHANNELS.CREDENTIALS_GET_LAST_SERVER, () => deps.credentials.getLastServer());

  ipcMain.handle(IPC_CHANNELS.CREDENTIALS_SET_LAST_SERVER, (_event, serverUrl: unknown) => {
    if (serverUrl !== null && (typeof serverUrl !== "string" || !serverUrl.trim())) {
      throw new Error("serverUrl must be a non-empty string or null");
    }
    deps.credentials.setLastServer(serverUrl);
  });

  ipcMain.handle(IPC_CHANNELS.HOMES_PAIR, async (_event, request: unknown) => {
    const candidate = request as Partial<HomePairRequest> | null;
    if (!deps.sealedHomes || typeof candidate?.relayUrl !== "string" || typeof candidate.code !== "string") {
      throw new Error("Invalid Home pairing request");
    }
    const session = await deps.sealedHomes().pairSession(candidate as HomePairRequest);
    deps.credentials.setSession(session);
    return session;
  });

  ipcMain.handle(IPC_CHANNELS.HOMES_PAIR_ACCOUNT, async (_event, homeMachineId: unknown): Promise<HomeAccountPairResult> => {
    if (!deps.sealedHomes || !deps.accountAuth) throw new Error("Cloud account support is unavailable.");
    if (typeof homeMachineId !== "string" || !homeMachineId.trim()) throw new Error("homeMachineId must be non-empty");
    const machines = await deps.accountAuth.listMachines();
    const home = machines.find((machine) => machine.id === homeMachineId && (machine.role ?? "home") === "home");
    if (!home) return { ok: false, wantsCode: false, status: null, message: "That Home isn't in your account any more." };
    // A fresh token, read here: it goes to the Home inside the sealed session and never reaches the window.
    const token = await deps.accountAuth.getActiveAccessToken();
    if (!token) return { ok: false, wantsCode: false, status: 401, message: "You're signed out of your account. Sign in again." };
    try {
      const session = await deps.sealedHomes().pairAccountSession(home, token);
      deps.credentials.setSession(session);
      return { ok: true, session };
    } catch (err) {
      return accountPairFailure(err);
    }
  });

  ipcMain.handle(IPC_CHANNELS.HUT_STATUS, () => deps.hut.status());
  ipcMain.handle(IPC_CHANNELS.HUT_START, () => deps.hut.start());
  ipcMain.handle(IPC_CHANNELS.HUT_PAIR_CODE, () => deps.hut.pairCode());
  ipcMain.handle(IPC_CHANNELS.HUT_STOP, () => deps.hut.stop());
  ipcMain.handle(IPC_CHANNELS.HUT_READ_LOGS, (_event, maxLines?: unknown) => {
    const count = typeof maxLines === "number" && Number.isFinite(maxLines) ? Math.max(10, Math.min(2000, Math.floor(maxLines))) : 200;
    return deps.hut.readLogs(count);
  });
  ipcMain.handle(IPC_CHANNELS.HUT_SET_KEEP_LIT, (_event, payload: unknown) => {
    const candidate = payload as Partial<HutKeepLit> | null;
    if (!candidate || typeof candidate.whenClosed !== "boolean" || typeof candidate.atLogin !== "boolean") {
      throw new Error("Invalid keep-lit payload");
    }
    return deps.hut.setKeepLit({ whenClosed: candidate.whenClosed, atLogin: candidate.atLogin });
  });

  const savedPaths = new Set<string>();

  function safeFilename(raw: string): string {
    const base = path.basename(raw.trim() || "download");
    const sanitized = Array.from(base, (ch) => {
      const code = ch.charCodeAt(0);
      return code < 32 || '<>:"/\\|?*'.includes(ch) ? "_" : ch;
    }).join("");
    return sanitized || "download";
  }

  function nextAvailablePath(dir: string, filename: string): string {
    const ext = path.extname(filename);
    const stem = ext ? filename.slice(0, -ext.length) : filename;
    let candidate = path.join(dir, filename);
    if (!fs.existsSync(candidate)) return candidate;
    for (let i = 1; i <= 9999; i += 1) {
      candidate = path.join(dir, `${stem} (${i})${ext}`);
      if (!fs.existsSync(candidate)) return candidate;
    }
    return path.join(dir, `${stem}-${Date.now()}${ext}`);
  }

  function bufferFromSaveRequest(req: SaveFileRequest): Buffer {
    if (typeof req.dataUrl === "string" && req.dataUrl.startsWith("data:")) {
      const comma = req.dataUrl.indexOf(",");
      if (comma > 0) {
        const meta = req.dataUrl.slice(0, comma);
        const payload = req.dataUrl.slice(comma + 1);
        if (meta.includes(";base64")) {
          return Buffer.from(payload, "base64");
        }
        return Buffer.from(decodeURIComponent(payload), "utf8");
      }
    }
    return Buffer.from(req.text ?? "", "utf8");
  }

  ipcMain.handle(IPC_CHANNELS.FILES_PICK, async (_event, options?: unknown): Promise<PickedFile[]> => {
    const win = deps.getWindow();
    const multi = Boolean((options as { multiple?: boolean } | undefined)?.multiple);
    const props: Array<"openFile" | "multiSelections"> = multi ? ["openFile", "multiSelections"] : ["openFile"];
    const result = win ? await dialog.showOpenDialog(win, { properties: props }) : await dialog.showOpenDialog({ properties: props });
    if (result.canceled) return [];
    pickedRegistry.grant(result.filePaths);
    return result.filePaths.map((filePath) => {
      let size = 0;
      try {
        size = fs.statSync(filePath).size;
      } catch {
        size = 0;
      }
      return { path: filePath, name: path.basename(filePath), size };
    });
  });

  ipcMain.handle(IPC_CHANNELS.FILES_READ_PICKED, (_event, rawPath: unknown): PickedFileContent | null => {
    if (typeof rawPath !== "string" || !rawPath.trim()) {
      throw new Error("filePath must be a non-empty string");
    }
    return pickedRegistry.readGranted(rawPath);
  });

  ipcMain.handle(IPC_CHANNELS.FILES_SAVE, async (_event, rawReq: unknown): Promise<SaveFileResult> => {
    const req = rawReq as Partial<SaveFileRequest> | null;
    if (!req || typeof req.name !== "string") {
      throw new Error("Invalid file save payload");
    }
    const cleanName = safeFilename(req.name);
    const downloadsDir = app.getPath("downloads");
    const win = deps.getWindow();
    let targetPath: string;
    if (req.mode === "dialog") {
      const filters = Array.isArray(req.filters)
        ? req.filters.filter(
            (f): f is SaveFileFilter =>
              Boolean(f) &&
              typeof f.name === "string" &&
              f.name.trim().length > 0 &&
              Array.isArray(f.extensions) &&
              f.extensions.length > 0 &&
              f.extensions.every((ext) => typeof ext === "string" && ext.trim().length > 0),
          )
        : undefined;
      const saveOpts: SaveDialogOptions = {
        defaultPath: path.join(downloadsDir, cleanName),
        ...(filters && filters.length > 0 ? { filters } : {}),
      };
      const picked = win ? await dialog.showSaveDialog(win, saveOpts) : await dialog.showSaveDialog(saveOpts);
      if (picked.canceled || !picked.filePath) {
        return { saved: false, path: null };
      }
      targetPath = path.resolve(picked.filePath);
    } else {
      fs.mkdirSync(downloadsDir, { recursive: true });
      targetPath = nextAvailablePath(downloadsDir, cleanName);
    }
    const bytes = bufferFromSaveRequest({ name: cleanName, dataUrl: req.dataUrl, text: req.text, mimeType: req.mimeType, mode: req.mode });
    fs.writeFileSync(targetPath, bytes);
    savedPaths.add(targetPath);
    shell.showItemInFolder(targetPath);
    return { saved: true, path: targetPath };
  });

  ipcMain.handle(IPC_CHANNELS.FILES_EXPORT_HTML_TO_PDF, async (_event, rawReq: unknown): Promise<ExportHtmlToPdfResult> => {
    const candidate = rawReq as Partial<ExportHtmlToPdfRequest> | null;
    if (!candidate || typeof candidate.html !== "string" || typeof candidate.defaultName !== "string") {
      throw new Error("Invalid HTML PDF export payload");
    }
    const result = await exportHtmlToPdf({ html: candidate.html, defaultName: candidate.defaultName }, { parentWindow: deps.getWindow() });
    if (result.saved && result.path) {
      savedPaths.add(result.path);
    }
    return result;
  });

  ipcMain.handle(IPC_CHANNELS.FILES_REGISTER_HTML_PREVIEW, (_event, rawHtml: unknown): HtmlPreviewRegistration | null => {
    if (!deps.htmlPreview) return null;
    if (typeof rawHtml !== "string") {
      throw new Error("HTML preview content must be a string");
    }
    return deps.htmlPreview.register(rawHtml);
  });

  ipcMain.handle(IPC_CHANNELS.FILES_RELEASE_HTML_PREVIEW, (_event, rawToken: unknown): void => {
    if (!deps.htmlPreview || typeof rawToken !== "string" || !rawToken.trim()) return;
    deps.htmlPreview.release(rawToken);
  });

  ipcMain.handle(IPC_CHANNELS.FILES_REVEAL, (_event, rawPath: unknown): boolean => {
    if (typeof rawPath !== "string" || !rawPath.trim()) return false;
    const resolved = path.resolve(rawPath);
    const downloadsDir = path.resolve(app.getPath("downloads"));
    const allowed = pickedRegistry.isGranted(resolved) || savedPaths.has(resolved) || resolved.startsWith(`${downloadsDir}${path.sep}`);
    if (!allowed || !fs.existsSync(resolved)) return false;
    shell.showItemInFolder(resolved);
    return true;
  });

  ipcMain.handle(IPC_CHANNELS.FILES_DECODE_HEIC, async (_event, rawBytes: unknown) => {
    if (rawBytes instanceof Uint8Array) {
      return decodeHeicToPng(rawBytes);
    }
    if (rawBytes instanceof ArrayBuffer) {
      return decodeHeicToPng(new Uint8Array(rawBytes));
    }
    return { ok: false, reason: "Invalid HEIC payload." };
  });

  ipcMain.handle(IPC_CHANNELS.SHELL_OPEN_EXTERNAL, async (_event, rawUrl: unknown) => {
    if (typeof rawUrl !== "string") return false;
    const safe = normalizeExternalUrl(rawUrl);
    if (!safe) return false;
    await shell.openExternal(safe);
    return true;
  });

  ipcMain.handle(IPC_CHANNELS.SHELL_NOTIFY, (_event, payload: unknown) => {
    const candidate = payload as Partial<NotificationPayload> | null;
    if (!candidate || typeof candidate.title !== "string" || !candidate.title.trim()) return;
    if (!Notification.isSupported()) return;
    const deepLink =
      typeof candidate.deepLink === "string" && candidate.deepLink.toLowerCase().startsWith("opensecond://")
        ? candidate.deepLink
        : undefined;
    const notification = new Notification(buildElectronNotificationOptions(candidate));
    notification.on("click", () => {
      deps.onNotificationClick?.(deepLink);
    });
    notification.show();
  });

  ipcMain.handle(IPC_CHANNELS.SHELL_SET_BADGE, (_event, rawCount: unknown) => {
    const count = typeof rawCount === "number" && Number.isFinite(rawCount) && rawCount > 0 ? Math.floor(rawCount) : 0;
    deps.onSetBadge?.(count);
  });

  ipcMain.handle(IPC_CHANNELS.SHELL_REQUEST_MICROPHONE, async () => {
    if (process.platform === "darwin" && typeof systemPreferences.askForMediaAccess === "function") {
      const granted = await systemPreferences.askForMediaAccess("microphone");
      return granted ? "granted" : "denied";
    }
    if (typeof systemPreferences.getMediaAccessStatus === "function") {
      const status = systemPreferences.getMediaAccessStatus("microphone");
      if (status === "granted" || status === "denied" || status === "restricted") return status;
    }
    return "granted";
  });

  ipcMain.handle(IPC_CHANNELS.UPDATER_STATUS, () => deps.updater?.getStatus() ?? { ...updaterState });

  ipcMain.handle(IPC_CHANNELS.UPDATER_CHECK, () =>
    deps.updater ? deps.updater.checkNow() : Promise.resolve({ ...updaterState, checking: false }),
  );

  ipcMain.handle(IPC_CHANNELS.UPDATER_SET_CHANNEL, (_event, channel: unknown) => {
    if (channel !== "alpha" && channel !== "beta" && channel !== "stable") {
      throw new Error("Invalid release channel");
    }
    if (deps.updater) {
      return deps.updater.setChannel(channel);
    }
    updaterState.channel = channel;
    return { ...updaterState };
  });

  ipcMain.handle(IPC_CHANNELS.UPDATER_DOWNLOAD, () => (deps.updater ? deps.updater.download() : Promise.resolve({ ...updaterState })));

  ipcMain.handle(IPC_CHANNELS.UPDATER_INSTALL, () => (deps.updater ? deps.updater.install() : Promise.resolve({ ...updaterState })));

  ipcMain.handle(IPC_CHANNELS.DEEPLINK_GET_PENDING, () => deps.consumePendingDeepLink?.() ?? null);

  ipcMain.handle(IPC_CHANNELS.MENU_SYNC_STATE, (_event, rawState: unknown) => {
    const candidate = rawState as Partial<MenuSyncState> | null;
    if (!candidate || typeof candidate.sidebarOpen !== "boolean") return;
    deps.onSyncMenuState?.({
      sidebarOpen: candidate.sidebarOpen,
      emberName: typeof candidate.emberName === "string" ? candidate.emberName : null,
    });
  });

  ipcMain.handle(IPC_CHANNELS.LOCK_STATUS, () => {
    return deps.lock
      ? deps.lock.getSnapshot()
      : {
          enabled: false,
          lockOnHide: true,
          idleTimeoutMs: 300_000,
          locked: false,
          hidden: false,
          covered: false,
          couldntAsk: false,
          unlocking: false,
          biometricAvailable: false,
          platformSupportsTouchId: process.platform === "darwin",
        };
  });

  ipcMain.handle(IPC_CHANNELS.LOCK_UPDATE_PREFS, (_event, rawPatch: unknown) => {
    if (!deps.lock || !rawPatch || typeof rawPatch !== "object") {
      return deps.lock?.getSnapshot() ?? null;
    }
    const patch = rawPatch as Partial<{ enabled: boolean; lockOnHide: boolean; idleTimeoutMs: number }>;
    return deps.lock.updatePrefs({
      ...(typeof patch.enabled === "boolean" ? { enabled: patch.enabled } : {}),
      ...(typeof patch.lockOnHide === "boolean" ? { lockOnHide: patch.lockOnHide } : {}),
      ...(typeof patch.idleTimeoutMs === "number" ? { idleTimeoutMs: patch.idleTimeoutMs } : {}),
    });
  });

  ipcMain.handle(IPC_CHANNELS.LOCK_NOW, () => {
    return deps.lock ? deps.lock.lockNow() : null;
  });

  ipcMain.handle(IPC_CHANNELS.LOCK_UNLOCK, () => {
    return deps.lock ? deps.lock.unlock() : Promise.resolve(null);
  });

  const emptyAccountState: AccountAuthState = {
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

  ipcMain.handle(IPC_CHANNELS.ACCOUNT_STATUS, () => {
    return deps.accountAuth ? deps.accountAuth.getState() : emptyAccountState;
  });

  ipcMain.handle(IPC_CHANNELS.ACCOUNT_START_DEVICE, (_event, rawCfg?: unknown) => {
    if (!deps.accountAuth) throw new Error("Cloud account support is unavailable.");
    const cfg = rawCfg && typeof rawCfg === "object" ? (rawCfg as AccountProviderConfig) : undefined;
    return deps.accountAuth.startDeviceGrant(cfg);
  });

  ipcMain.handle(IPC_CHANNELS.ACCOUNT_START_PKCE, (_event, rawCfg?: unknown, rawProvider?: unknown) => {
    if (!deps.accountAuth) throw new Error("Cloud account support is unavailable.");
    const cfg = rawCfg && typeof rawCfg === "object" ? (rawCfg as AccountProviderConfig) : undefined;
    const provider = isAccountSignInProvider(rawProvider) ? rawProvider : undefined;
    return deps.accountAuth.startPkceSignIn(cfg, provider);
  });

  ipcMain.handle(IPC_CHANNELS.ACCOUNT_CANCEL_SIGNIN, () => {
    return deps.accountAuth ? deps.accountAuth.cancelSignIn() : emptyAccountState;
  });

  ipcMain.handle(IPC_CHANNELS.ACCOUNT_SWITCH, (_event, key: unknown) => {
    if (!deps.accountAuth) throw new Error("Cloud account support is unavailable.");
    if (typeof key !== "string" || !key.trim()) throw new Error("Account key must be non-empty");
    return deps.accountAuth.switchAccount(key);
  });

  ipcMain.handle(IPC_CHANNELS.ACCOUNT_SIGN_OUT, (_event, key?: unknown) => {
    if (!deps.accountAuth) return emptyAccountState;
    return deps.accountAuth.signOut(typeof key === "string" && key.trim() ? key : undefined);
  });

  ipcMain.handle(IPC_CHANNELS.ACCOUNT_DELETE, (_event, key?: unknown): Promise<AccountDeleteResult> => {
    if (!deps.accountAuth) {
      return Promise.resolve({ state: emptyAccountState, deletedRemotely: false, openedManagementUrl: null });
    }
    return deps.accountAuth.deleteAccount(typeof key === "string" && key.trim() ? key : undefined);
  });

  ipcMain.handle(IPC_CHANNELS.ACCOUNT_LIST_MACHINES, () => {
    if (!deps.accountAuth) return [];
    return deps.accountAuth.listMachines();
  });

  ipcMain.handle(IPC_CHANNELS.ACCOUNT_LINK_MACHINE, (_event, rawLink: unknown) => {
    if (!deps.accountAuth) throw new Error("Cloud account support is unavailable.");
    const link = rawLink as Partial<AccountSignedLink> | null;
    if (!link || typeof link.publicKey !== "string" || typeof link.signature !== "string" || typeof link.account !== "string") {
      throw new Error("Invalid signed link payload");
    }
    return deps.accountAuth.linkMachine(link as AccountSignedLink);
  });

  ipcMain.handle(IPC_CHANNELS.ACCOUNT_UNLINK_MACHINE, (_event, machineId: unknown) => {
    if (!deps.accountAuth) throw new Error("Cloud account support is unavailable.");
    if (typeof machineId !== "string" || !machineId.trim()) throw new Error("machineId must be non-empty");
    return deps.accountAuth.unlinkMachine(machineId);
  });

  ipcMain.handle(IPC_CHANNELS.ACCOUNT_JOIN_HOME, async (_event, homeMachineId: unknown) => {
    if (!deps.accountAuth || !deps.joinHome) throw new Error("Cloud account support is unavailable.");
    if (typeof homeMachineId !== "string" || !homeMachineId.trim()) throw new Error("homeMachineId must be non-empty");
    const machines = await deps.accountAuth.listMachines();
    const home = machines.find((machine) => machine.id === homeMachineId && (machine.role ?? "home") === "home");
    if (!home) throw new Error("That Home isn't in your account any more.");
    const token = await deps.accountAuth.getActiveAccessToken();
    if (!token) throw new Error("You're signed out of your account. Sign in again.");
    return deps.joinHome(home, token);
  });

  ipcMain.handle(IPC_CHANNELS.ACCOUNT_ACCESS_TOKEN, () => {
    if (!deps.accountAuth) return null;
    return deps.accountAuth.getActiveAccessToken();
  });

  ipcMain.handle(IPC_CHANNELS.CACHE_READ_WORKSPACE, (_event, serverUrl: unknown) => {
    if (!deps.snapshotCache || typeof serverUrl !== "string" || !serverUrl.trim()) return null;
    return deps.snapshotCache.readWorkspace(serverUrl);
  });

  ipcMain.handle(IPC_CHANNELS.CACHE_WRITE_WORKSPACE, (_event, rawSnapshot: unknown) => {
    if (!deps.snapshotCache || !rawSnapshot || typeof rawSnapshot !== "object") return;
    const candidate = rawSnapshot as Partial<SnapshotWorkspaceData>;
    if (
      typeof candidate.serverUrl !== "string" ||
      !candidate.serverUrl.trim() ||
      typeof candidate.activeRoom !== "number" ||
      !candidate.state
    ) {
      throw new Error("Invalid workspace snapshot payload");
    }
    deps.snapshotCache.writeWorkspace(candidate as SnapshotWorkspaceData);
  });

  ipcMain.handle(IPC_CHANNELS.CACHE_READ_ROOM, (_event, serverUrl: unknown, roomId: unknown) => {
    if (!deps.snapshotCache || typeof serverUrl !== "string" || !serverUrl.trim()) return null;
    if (typeof roomId !== "number" || !Number.isFinite(roomId) || roomId <= 0) return null;
    return deps.snapshotCache.readRoom(serverUrl, roomId);
  });

  ipcMain.handle(IPC_CHANNELS.CACHE_WRITE_ROOM, (_event, rawSnapshot: unknown) => {
    if (!deps.snapshotCache || !rawSnapshot || typeof rawSnapshot !== "object") return;
    const candidate = rawSnapshot as Partial<SnapshotRoomData>;
    if (
      typeof candidate.serverUrl !== "string" ||
      !candidate.serverUrl.trim() ||
      typeof candidate.roomId !== "number" ||
      !Array.isArray(candidate.messages)
    ) {
      throw new Error("Invalid room snapshot payload");
    }
    deps.snapshotCache.writeRoom(candidate as SnapshotRoomData);
  });

  ipcMain.handle(IPC_CHANNELS.CACHE_CLEAR_SERVER, (_event, serverUrl: unknown) => {
    if (!deps.snapshotCache || typeof serverUrl !== "string" || !serverUrl.trim()) return;
    deps.snapshotCache.clearServer(serverUrl);
  });

  ipcMain.handle(IPC_CHANNELS.CACHE_CLEAR_ALL, () => {
    deps.snapshotCache?.clearAll();
  });

  ipcMain.handle(IPC_CHANNELS.MIRROR_HYDRATE_COLD_STATE, (event, rawReq: unknown) => {
    assertMainRendererSender(event, deps.getWindow);
    if (!deps.mirrorHost || !rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) return null;
    const candidate = rawReq as Partial<MirrorHydrateColdStateRequest>;
    if (!isValidMirrorServerUrl(candidate.serverUrl) || !isPositiveInteger(candidate.activeRoomId)) return null;
    if (candidate.messageLimit !== undefined && !isPositiveFiniteNumber(candidate.messageLimit)) return null;
    return deps.mirrorHost.hydrateColdState(candidate.serverUrl, candidate.activeRoomId, candidate.messageLimit);
  });

  ipcMain.handle(IPC_CHANNELS.MIRROR_LIST_ROOM_MESSAGES, (event, rawReq: unknown) => {
    assertMainRendererSender(event, deps.getWindow);
    if (!deps.mirrorHost || !rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) return [];
    const candidate = rawReq as Partial<MirrorListRoomMessagesRequest>;
    if (!isValidMirrorServerUrl(candidate.serverUrl) || !isPositiveInteger(candidate.roomId)) return [];
    if (candidate.limit !== undefined && !isPositiveFiniteNumber(candidate.limit)) return [];
    return deps.mirrorHost.listRoomMessages(candidate.serverUrl, candidate.roomId, candidate.limit);
  });

  ipcMain.handle(IPC_CHANNELS.MIRROR_GET_ROOM, (event, rawReq: unknown) => {
    assertMainRendererSender(event, deps.getWindow);
    if (!deps.mirrorHost || !rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) return null;
    const candidate = rawReq as Partial<MirrorGetRoomRequest>;
    if (!isValidMirrorServerUrl(candidate.serverUrl) || !isPositiveInteger(candidate.roomId)) return null;
    return deps.mirrorHost.getRoom(candidate.serverUrl, candidate.roomId);
  });

  ipcMain.handle(IPC_CHANNELS.MIRROR_APPLY_SYNC_ENVELOPE, (event, rawReq: unknown) => {
    assertMainRendererSender(event, deps.getWindow);
    if (!deps.mirrorHost) return null;
    if (!rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) {
      throw new Error("Invalid mirror sync envelope payload");
    }
    const candidate = rawReq as Partial<MirrorApplySyncEnvelopeRequest>;
    if (!isValidMirrorServerUrl(candidate.serverUrl)) {
      throw new Error("Invalid mirror serverUrl");
    }
    if (
      !candidate.envelope ||
      typeof candidate.envelope !== "object" ||
      Array.isArray(candidate.envelope) ||
      typeof candidate.envelope.seq !== "number" ||
      !Number.isFinite(candidate.envelope.seq)
    ) {
      throw new Error("Invalid mirror sync envelope payload");
    }
    if (candidate.etag !== undefined && candidate.etag !== null && typeof candidate.etag !== "string") {
      throw new Error("Invalid mirror sync etag");
    }
    if (
      candidate.options !== undefined &&
      (typeof candidate.options !== "object" || candidate.options === null || Array.isArray(candidate.options))
    ) {
      throw new Error("Invalid mirror sync options");
    }
    return deps.mirrorHost.applySyncEnvelope(candidate.serverUrl, candidate.envelope, candidate.etag, candidate.options);
  });

  ipcMain.handle(IPC_CHANNELS.MIRROR_INGEST_LEGACY_STATE, (event, rawReq: unknown) => {
    assertMainRendererSender(event, deps.getWindow);
    if (!deps.mirrorHost) return false;
    if (!rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) {
      throw new Error("Invalid mirror legacy state payload");
    }
    const candidate = rawReq as Partial<MirrorIngestLegacyStateRequest>;
    if (!isValidMirrorServerUrl(candidate.serverUrl)) {
      throw new Error("Invalid mirror serverUrl");
    }
    if (!isPositiveInteger(candidate.roomId)) {
      throw new Error("Invalid mirror roomId");
    }
    if (!candidate.state || typeof candidate.state !== "object" || Array.isArray(candidate.state)) {
      throw new Error("Invalid mirror legacy state payload");
    }
    if (candidate.etag !== undefined && candidate.etag !== null && typeof candidate.etag !== "string") {
      throw new Error("Invalid mirror legacy state etag");
    }
    return deps.mirrorHost.ingestLegacyState(candidate.serverUrl, candidate.roomId, candidate.state, candidate.etag);
  });

  ipcMain.handle(IPC_CHANNELS.MIRROR_UPSERT_ROOM_MESSAGES, (event, rawReq: unknown) => {
    assertMainRendererSender(event, deps.getWindow);
    if (!deps.mirrorHost) return false;
    if (!rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) {
      throw new Error("Invalid mirror messages payload");
    }
    const candidate = rawReq as Partial<MirrorUpsertRoomMessagesRequest>;
    if (!isValidMirrorServerUrl(candidate.serverUrl)) {
      throw new Error("Invalid mirror serverUrl");
    }
    if (!isPositiveInteger(candidate.roomId)) {
      throw new Error("Invalid mirror roomId");
    }
    if (
      !Array.isArray(candidate.messages) ||
      !candidate.messages.every(
        (item) =>
          Boolean(item) &&
          typeof item === "object" &&
          typeof (item as { id?: unknown }).id === "number" &&
          Number.isFinite((item as { id: number }).id),
      )
    ) {
      throw new Error("Invalid mirror messages payload");
    }
    const opts: { hasEarlier?: boolean; replaceAllForRoom?: boolean } = {};
    if (typeof candidate.hasEarlier === "boolean") opts.hasEarlier = candidate.hasEarlier;
    if (typeof candidate.replaceAllForRoom === "boolean") opts.replaceAllForRoom = candidate.replaceAllForRoom;
    return deps.mirrorHost.upsertRoomMessages(candidate.serverUrl, candidate.roomId, candidate.messages as readonly MirrorChatMsg[], opts);
  });

  ipcMain.handle(IPC_CHANNELS.MIRROR_SEARCH_MESSAGES, (event, rawReq: unknown) => {
    assertMainRendererSender(event, deps.getWindow);
    if (!deps.mirrorHost || !rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) return [];
    const candidate = rawReq as Partial<MirrorSearchMessagesRequest>;
    if (!isValidMirrorServerUrl(candidate.serverUrl) || typeof candidate.query !== "string" || !candidate.query.trim()) return [];
    if (candidate.roomIds !== undefined && (!Array.isArray(candidate.roomIds) || !candidate.roomIds.every(isPositiveInteger))) {
      return [];
    }
    return deps.mirrorHost.searchMessages(candidate.serverUrl, candidate.query, candidate.roomIds);
  });

  ipcMain.handle(IPC_CHANNELS.MIRROR_CLEAR_SERVER, (event, serverUrl: unknown) => {
    assertMainRendererSender(event, deps.getWindow);
    if (!deps.mirrorHost || !isValidMirrorServerUrl(serverUrl)) return;
    deps.mirrorHost.clearServer(serverUrl);
  });

  ipcMain.handle(IPC_CHANNELS.MIRROR_CLEAR_ALL, (event) => {
    assertMainRendererSender(event, deps.getWindow);
    deps.mirrorHost?.clearAll();
  });

  ipcMain.handle(IPC_CHANNELS.CLAUDE_STATUS, async (_event, rawOptions: unknown) => {
    const parsed = parseClaudeProbeOptions(rawOptions);
    return parsed.ok ? probeLocalClaudeStatus(parsed.value) : { state: "error" as const, loggedIn: false, detail: parsed.error };
  });

  ipcMain.handle(IPC_CHANNELS.CLAUDE_SIGN_IN, async (_event, rawOptions: unknown) => {
    const parsed = parseClaudeProbeOptions(rawOptions);
    return parsed.ok ? launchClaudeSignIn(parsed.value) : { launched: false, command: "claude auth login", detail: parsed.error };
  });

  ipcMain.handle(IPC_CHANNELS.CLAUDE_INSTALL, async () => launchClaudeInstall());
}

function parseClaudeProbeOptions(raw: unknown): { ok: true; value: ClaudeProbeOptions } | { ok: false; error: string } {
  if (raw === undefined || raw === null) return { ok: true, value: {} };
  if (typeof raw !== "object" || Array.isArray(raw)) return { ok: false, error: "Invalid options." };
  const rec = raw as Record<string, unknown>;
  const out: ClaudeProbeOptions = {};
  for (const key of ["binaryPath", "configDir"] as const) {
    const v = rec[key];
    if (v === undefined || v === null) continue;
    if (typeof v !== "string") return { ok: false, error: `Invalid ${key}.` };
    if (!v.trim()) continue;
    const clean = sanitizeClaudeInput(v);
    if (!clean) return { ok: false, error: `Invalid ${key}.` };
    out[key] = clean;
  }
  return { ok: true, value: out };
}

function assertMainRendererSender(event: IpcMainInvokeEvent, getWindow: () => BrowserWindow | null): void {
  const win = getWindow();
  if (!win || win.isDestroyed()) return;
  if (event.sender.id !== win.webContents.id) {
    throw new Error("Unauthorized IPC sender");
  }
  if (event.senderFrame && event.senderFrame !== win.webContents.mainFrame) {
    throw new Error("IPC calls are only allowed from the main frame");
  }
}

function isPositiveInteger(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value > 0;
}

function isPositiveFiniteNumber(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value > 0;
}
