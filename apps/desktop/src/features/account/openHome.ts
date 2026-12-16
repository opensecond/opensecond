import { isLoopbackServerUrl, relayConnectHint } from "@/api/account.ts";
import type { AccountLinkedMachine, HomeAccountPairResult, OpenSecondBridge, SessionTokens } from "@/shared/ipc.ts";
import { relayUrlMachineId, sealedHomeMachineId, sealedHomeUrl } from "@/shared/sealedHome.ts";

/** What opening a Home takes: a session this computer already holds (open it now), or pairing over its sealed relay. */
export type HomeOpenPlan = { kind: "session"; session: SessionTokens } | { kind: "pair"; relayUrl: string };

export type HomeOpenBridge = Pick<OpenSecondBridge, "credentials" | "homes">;

/** Whether a server answers at `baseUrl` now (a direct address only answers on its own network). */
export type ReachProbe = (baseUrl: string) => Promise<boolean>;

/** Asks the server's health route, giving up after a short wait. */
export const probeServer: ReachProbe = async (baseUrl) => {
  try {
    const res = await fetch(`${baseUrl.replace(/\/+$/, "")}/api/health`, { signal: AbortSignal.timeout(2_500) });
    return res.ok;
  } catch {
    return false;
  }
};

/**
 * Plans opening `home` from the account's list, with no address to type: a session at its sealed address opens it; a
 * session held at a direct address (paired earlier by its address) opens it when that address answers, as it does on
 * the Home's own network; otherwise it pairs over its sealed relay: on the account, or with its code when it won't take the
 * account (`pairHomeWithAccount`).
 */
export async function planHomeOpen(
  home: AccountLinkedMachine,
  bridge: HomeOpenBridge,
  probe: ReachProbe = probeServer,
): Promise<HomeOpenPlan> {
  const relayUrl = relayConnectHint(home);
  const sealed = await bridge.credentials.getSession(sealedHomeUrl(home.id)).catch(() => null);
  if (sealed?.accessToken) return { kind: "session", session: sealed };

  const reachable = relayUrlMachineId(relayUrl) === home.id;
  const saved = await bridge.credentials.listServers().catch(() => [] as string[]);
  for (const url of saved) {
    if (sealedHomeMachineId(url)) continue;
    const held = await bridge.credentials.getSession(url).catch(() => null);
    if (!held?.accessToken || held.machineId !== home.id) continue;
    // This computer's own server, a Home with no relay, or a direct address that answers: the session opens as it is.
    if (isLoopbackServerUrl(held.serverUrl) || !reachable || (await probe(held.serverUrl))) return { kind: "session", session: held };
  }

  if (!reachable) throw new Error(`${home.name} has no relay address to open it by. Pair it with its address instead.`);
  return { kind: "pair", relayUrl };
}

/** A pairing code as typed, or the code in a pasted pairing link (`…#code=ABCD-EFGH`). */
export function pairCodeOf(input: string): string {
  const trimmed = input.trim();
  const hash = trimmed.indexOf("#");
  if (hash >= 0) {
    const code = new URLSearchParams(trimmed.slice(hash + 1)).get("code");
    if (code) return code.trim();
  }
  return trimmed;
}

/**
 * Pairs with the account's `home` on the account, with no code (the account is the source of truth for who may pair with
 * its Homes); the main process keeps the session. Null where the app can't (an older desktop shell): the code it is then.
 */
export async function pairHomeWithAccount(home: AccountLinkedMachine, bridge: HomeOpenBridge): Promise<HomeAccountPairResult | null> {
  if (!bridge.homes?.pairWithAccount) return null;
  return bridge.homes.pairWithAccount(home.id);
}

/** Pairs with the Home at `relayUrl` by its code over the sealed relay; the main process keeps the session. */
export async function pairHomeByCode(relayUrl: string, code: string, bridge: HomeOpenBridge): Promise<SessionTokens> {
  const typed = pairCodeOf(code);
  if (!typed) throw new Error("Enter the pairing code shown on your Home.");
  if (!bridge.homes) throw new Error("Pairing over the relay works in the OpenSecond desktop app.");
  return bridge.homes.pair({ relayUrl, code: typed });
}
