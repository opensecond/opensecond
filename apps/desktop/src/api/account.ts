import type { OpenSecondApiClient } from "@/api/client.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type {
  AccountAuthState,
  AccountDeleteResult,
  AccountLinkedMachine,
  AccountProviderConfig,
  AccountSignInProvider,
  AccountSummary,
} from "@/shared/ipc.ts";
import { preferredRelayUrl } from "@/shared/sealedHome.ts";

/** Checks whether a hut base URL targets this computer (loopback only). */
export function isLoopbackServerUrl(rawUrl: string | null | undefined): boolean {
  if (!rawUrl) return false;
  try {
    const parsed = new URL(rawUrl);
    const host = parsed.hostname.toLowerCase();
    return host === "127.0.0.1" || host === "localhost" || host === "[::1]" || host === "::1";
  } catch {
    return false;
  }
}

/** Formats a linked machine's last-seen millisecond timestamp into human-readable relative copy. */
export function formatMachineLastSeen(lastSeenMs: number | null, nowMs: number = Date.now()): string {
  if (!lastSeenMs || !Number.isFinite(lastSeenMs)) return "Never connected";
  const diffSec = Math.max(0, Math.floor((nowMs - lastSeenMs) / 1000));
  if (diffSec < 60) return "just now";
  const mins = Math.floor(diffSec / 60);
  if (mins < 60) return `${mins}m ago`;
  const hours = Math.floor(mins / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.floor(hours / 24);
  return `${days}d ago`;
}

/**
 * Where to open a linked machine: prefers the regional gateway URL reported by the directory,
 * falling back to `relayUrl` as it is.
 */
export function relayConnectHint(machine: AccountLinkedMachine): string {
  return preferredRelayUrl(machine);
}

/** Renderer client facade over the Electron main-process cloud account vault & OIDC manager. */
export const cloudAccountApi = {
  getStatus: (): Promise<AccountAuthState> => getDesktopBridge().account.getStatus(),
  startDeviceGrant: (config?: AccountProviderConfig): Promise<AccountAuthState> => getDesktopBridge().account.startDeviceGrant(config),
  startPkce: (config?: AccountProviderConfig, provider?: AccountSignInProvider): Promise<AccountAuthState> =>
    getDesktopBridge().account.startPkce(config, provider),
  cancelSignIn: (): Promise<AccountAuthState> => getDesktopBridge().account.cancelSignIn(),
  switchAccount: (key: string): Promise<AccountAuthState> => getDesktopBridge().account.switchAccount(key),
  signOut: (key?: string): Promise<AccountAuthState> => getDesktopBridge().account.signOut(key),
  deleteAccount: (key?: string): Promise<AccountDeleteResult> => getDesktopBridge().account.deleteAccount(key),
  listMachines: (): Promise<AccountLinkedMachine[]> => getDesktopBridge().account.listMachines(),
  unlinkMachine: (machineId: string): Promise<void> => getDesktopBridge().account.unlinkMachine(machineId),
  onChange: (listener: (state: AccountAuthState) => void): (() => void) => getDesktopBridge().account.onChange(listener),
};

/** Whether a listed computer is a Home (directories before roles list only Homes). */
export function isHomeMachine(machine: AccountLinkedMachine): boolean {
  return (machine.role ?? "home") === "home";
}

/** The account's Homes other than this computer, connected ones first. */
export function otherHomes(
  machines: readonly AccountLinkedMachine[] | null | undefined,
  thisPublicKey: string | null,
): AccountLinkedMachine[] {
  return (machines ?? [])
    .filter((machine) => isHomeMachine(machine) && machine.publicKey !== thisPublicKey)
    .sort((a, b) => +b.connected - +a.connected);
}

/**
 * Signs a link statement on the local hut server and registers the machine with the active cloud account directory:
 * as a Home, or (with `joinHome`) as a Device of that Home.
 */
export async function linkLocalHutToAccount(
  client: OpenSecondApiClient | null,
  activeServerUrl: string | null | undefined,
  account: AccountSummary,
  options: { joinHome?: AccountLinkedMachine } = {},
): Promise<AccountLinkedMachine> {
  if (!client || !activeServerUrl) {
    throw new Error("This computer's server isn't running yet. Try again in a moment.");
  }
  if (!isLoopbackServerUrl(activeServerUrl)) {
    throw new Error(`Adding a computer works with the server on this computer only; this app talks to ${activeServerUrl}.`);
  }
  const signedLink = await client.linkStatement({
    account: account.accountId,
    relayDomain: account.relayDomain,
  });
  const home = options.joinHome;
  const role = signedLink.role === "home" || signedLink.role === "device" ? signedLink.role : undefined;
  return getDesktopBridge().account.linkMachine(
    home
      ? { ...signedLink, role: "device", homeMachineId: home.id }
      : { ...signedLink, role, homeMachineId: signedLink.homeMachineId ?? undefined },
  );
}
