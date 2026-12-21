import type { DirectoryMachine } from "@/account/directory";
import { relative } from "@/format/time";

/** A Home keeps the account's chats; a directory before roles lists every machine as one (an empty role). */
export function isHome(machine: DirectoryMachine): boolean {
  return (machine.role === "home" || machine.role === "") && machine.relayUrl !== "";
}

/** Connected now, or when it last was. */
export function seenText(machine: DirectoryMachine, now: Date = new Date()): string {
  if (machine.connected) return "Connected";
  return machine.lastSeen === null ? "Never connected" : `Last seen ${relative(new Date(machine.lastSeen), now)}`;
}

/**
 * The muted line under a computer's name on the account's list: connecting to it, or when it was last seen while it is
 * away; the Devices that joined a Home ("Helpers: Linux PC, MacBook Pro"), or the Home a Device helps; and whether this
 * phone uses it. A connected Home with nothing else to say is just "Home computer".
 */
export function computerLine(
  machine: DirectoryMachine,
  all: readonly DirectoryMachine[],
  { paired, connecting, now = new Date() }: { paired: string | null; connecting: string | null; now?: Date },
): string {
  const home = isHome(machine);
  const helpers = home ? all.filter((m) => m.id !== machine.id && m.homeMachineId === machine.id).map((m) => m.name) : [];
  const helps = !home && machine.homeMachineId ? all.find((m) => m.id === machine.homeMachineId)?.name : undefined;
  const parts = [
    connecting === machine.id ? "Connecting with your account…" : machine.connected ? null : seenText(machine, now),
    helpers.length > 0 ? `Helpers: ${helpers.join(", ")}` : null,
    helps ? `Helps ${helps}` : null,
    machine.id === paired ? "This phone uses it" : null,
  ].filter((part): part is string => part !== null);
  if (parts.length > 0) return parts.join(" · ");
  return home ? "Home computer" : "Device";
}
