// A Home this computer reaches through its sealed relay (or, when it answers, one of its direct routes) is opened at
// `opensecond-home://<machine id>`: a private scheme the main process serves, carrying each request over the Home's
// encrypted session. The app then treats it as any other server address.

export const SEALED_HOME_SCHEME = "opensecond-home";
export const SEALED_HOME_PROTOCOL = `${SEALED_HOME_SCHEME}:`;

const MACHINE_ID = /^[a-z2-7]{32}$/;

/** The address the app opens a sealed Home at. */
export function sealedHomeUrl(machineId: string): string {
  return `${SEALED_HOME_SCHEME}://${machineId}`;
}

/** The machine id of a sealed Home address, or null when `url` isn't one. */
export function sealedHomeMachineId(url: string | null | undefined): string | null {
  if (!url) return null;
  const match = /^opensecond-home:\/\/([a-z2-7]{32})\/?$/.exec(url.trim());
  return match ? match[1]! : null;
}

/** The machine id in a sealed relay address (`wss://<relay>/v1/sealed/<machine id>`), or null. */
export function relayUrlMachineId(relayUrl: string | null | undefined): string | null {
  if (!relayUrl) return null;
  const match = /^(?:wss|https):\/\/[^/?#]+\/v1\/sealed\/([^/?#]+)$/.exec(relayUrl.trim());
  return match && MACHINE_ID.test(match[1]!) ? match[1]! : null;
}

/** Picks a Directory machine's preferred relay URL: regional `gatewayUrl` first, falling back to `relayUrl`. */
export function preferredRelayUrl(machine: { id: string; relayUrl: string; gatewayUrl?: string | null }): string {
  const gateway = machine.gatewayUrl?.trim();
  if (gateway && MACHINE_ID.test(machine.id)) {
    try {
      const parsed = new URL(gateway);
      if (
        (parsed.protocol === "https:" || parsed.protocol === "wss:") &&
        !parsed.username &&
        !parsed.password &&
        !parsed.search &&
        !parsed.hash &&
        (parsed.pathname === "" || parsed.pathname === "/")
      ) {
        return `wss://${parsed.host}/v1/sealed/${machine.id}`;
      }
    } catch {
      // Fall back to relayUrl.
    }
  }
  return machine.relayUrl.trim();
}
