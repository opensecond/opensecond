import fs from "node:fs";
import path from "node:path";
import type { SessionTokens } from "../src/shared/ipc.ts";
import { SEALED_HOME_SCHEME } from "../src/shared/sealedHome.ts";

/** A sealed Home's address before the rename (Emberhut is now OpenSecond), and now. */
const LEGACY_HOME_PREFIX = "emberhut-home://";
const HOME_PREFIX = `${SEALED_HOME_SCHEME}://`;

/** `url` with a sealed Home's address from before the rename read as the current one. */
function currentHomeUrl(url: string): string {
  return url.startsWith(LEGACY_HOME_PREFIX) ? HOME_PREFIX + url.slice(LEGACY_HOME_PREFIX.length) : url;
}

export interface CipherBackend {
  isAvailable: () => boolean;
  encrypt: (plaintext: string) => Buffer;
  decrypt: (ciphertext: Buffer) => string;
}

interface StoredEnvelope {
  encrypted: boolean;
  data: string;
}

type VaultMap = Record<string, StoredEnvelope>;

/** Normalizes server base URLs to a canonical origin+path key without trailing slashes. */
export function normalizeServerKey(serverUrl: string): string {
  const trimmed = serverUrl.trim();
  const parsed = new URL(trimmed);
  const cleanPath = parsed.pathname.replace(/\/+$/, "");
  // A sealed Home's address (`opensecond-home://<machine id>`) has no web origin: its scheme and host name it.
  const origin = parsed.origin === "null" ? `${parsed.protocol}//${parsed.host}` : parsed.origin;
  return `${origin}${cleanPath}`;
}

// Vault entries that are not server sessions: named secrets, and the server the person last opened.
const SECRET_PREFIX = "secret:";
const LAST_SERVER_KEY = "app:lastServer";

function isServerKey(key: string): boolean {
  return !key.startsWith(SECRET_PREFIX) && key !== LAST_SERVER_KEY;
}

/** `safeStorage`-backed session vault writing owner-only (`0600`) encrypted session records. */
export class CredentialStore {
  constructor(
    private readonly vaultPath: string,
    private readonly cipher: CipherBackend,
  ) {}

  private readMap(): VaultMap {
    try {
      const raw = fs.readFileSync(this.vaultPath, "utf8");
      const parsed = JSON.parse(raw) as unknown;
      return parsed && typeof parsed === "object" ? (parsed as VaultMap) : {};
    } catch {
      return {};
    }
  }

  private writeMap(map: VaultMap): void {
    fs.mkdirSync(path.dirname(this.vaultPath), { recursive: true, mode: 0o700 });
    const tmp = `${this.vaultPath}.tmp`;
    fs.writeFileSync(tmp, JSON.stringify(map, null, 2), { encoding: "utf8", mode: 0o600 });
    fs.renameSync(tmp, this.vaultPath);
  }

  private open(entry: StoredEnvelope | undefined): string | null {
    if (!entry) return null;
    try {
      if (!entry.encrypted) return Buffer.from(entry.data, "base64").toString("utf8");
      return this.cipher.isAvailable() ? this.cipher.decrypt(Buffer.from(entry.data, "base64")) : null;
    } catch {
      return null;
    }
  }

  private seal(plaintext: string): StoredEnvelope {
    return this.cipher.isAvailable()
      ? { encrypted: true, data: this.cipher.encrypt(plaintext).toString("base64") }
      : { encrypted: false, data: Buffer.from(plaintext, "utf8").toString("base64") };
  }

  private put(key: string, plaintext: string | null): void {
    const map = this.readMap();
    if (plaintext === null) {
      if (!(key in map)) return;
      delete map[key];
    } else {
      map[key] = this.seal(plaintext);
    }
    this.writeMap(map);
  }

  getSession(serverUrl: string): SessionTokens | null {
    const json = this.open(this.readMap()[normalizeServerKey(serverUrl)]);
    if (!json) return null;
    try {
      const parsed = JSON.parse(json) as Partial<SessionTokens>;
      if (typeof parsed.accessToken !== "string" || typeof parsed.serverUrl !== "string") return null;
      return { ...(parsed as SessionTokens), serverUrl: currentHomeUrl(parsed.serverUrl) };
    } catch {
      return null;
    }
  }

  setSession(session: SessionTokens): void {
    const key = normalizeServerKey(session.serverUrl);
    this.put(key, JSON.stringify({ ...session, serverUrl: key }));
  }

  clearSession(serverUrl: string): void {
    this.put(normalizeServerKey(serverUrl), null);
  }

  /** A named secret (this computer's device key, a Home's relay pin and routes), encrypted like the sessions. */
  getSecret(name: string): string | null {
    return this.open(this.readMap()[`${SECRET_PREFIX}${name}`]);
  }

  setSecret(name: string, value: string): void {
    this.put(`${SECRET_PREFIX}${name}`, value);
  }

  clearSecret(name: string): void {
    this.put(`${SECRET_PREFIX}${name}`, null);
  }

  /** The server the person last opened, which the app opens first on its next start. */
  getLastServer(): string | null {
    const last = this.open(this.readMap()[LAST_SERVER_KEY]);
    return last === null ? null : currentHomeUrl(last);
  }

  /**
   * Once at start: the sessions of sealed Homes kept under their address from before the rename
   * (`emberhut-home://<machine id>`) move to the current one, so the app still finds them. A session already under the
   * current address wins and the old one is dropped. Entries move as they are, nothing decrypted: the address inside
   * is read as the current one (`getSession`, `getLastServer`). Returns how many moved or were dropped.
   */
  adoptLegacyHomeKeys(): number {
    const map = this.readMap();
    let changed = 0;
    for (const key of Object.keys(map)) {
      const current = currentHomeUrl(key);
      if (current === key) continue;
      if (!(current in map)) map[current] = map[key]!;
      delete map[key];
      changed += 1;
    }
    if (changed > 0) this.writeMap(map);
    return changed;
  }

  setLastServer(serverUrl: string | null): void {
    this.put(LAST_SERVER_KEY, serverUrl === null ? null : normalizeServerKey(serverUrl));
  }

  /** Lists every server URL currently stored in the credential vault. */
  listServers(): string[] {
    return Object.keys(this.readMap()).filter(isServerKey);
  }
}

/** The vault as the key-value storage the sealed Homes keep their keys and routes in (as named secrets). */
export function vaultStorage(store: CredentialStore): {
  getItem(key: string): Promise<string | null>;
  setItem(key: string, value: string): Promise<void>;
  deleteItem(key: string): Promise<void>;
} {
  return {
    getItem: (key) => Promise.resolve(store.getSecret(key)),
    setItem: (key, value) => Promise.resolve(store.setSecret(key, value)),
    deleteItem: (key) => Promise.resolve(store.clearSecret(key)),
  };
}
