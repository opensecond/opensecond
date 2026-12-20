import type { ActionKind, Approval, ConnectionGroupView, ConnectionView } from "@/api/types.ts";

/** Action kinds whose capability-gate policy refuses standing `allow`. */
export const FIXED_CORE_ACTION_KINDS: ReadonlySet<string> = new Set([
  "payment",
  "credential",
  "secret",
  "account_security",
  "as_owner",
  "install_agent",
]);

/** Whether an approval action kind is governed by a fixed-core capability gate. */
export function isFixedCoreAction(kind: ActionKind): boolean {
  return FIXED_CORE_ACTION_KINDS.has(kind);
}

/** Human-readable gate badge label for unified capability-gate approvals. */
export function capabilityGateLabel(kind: ActionKind): string {
  return isFixedCoreAction(kind) ? "Fixed-core gate" : "Capability gate";
}

/** Matches an approval's `target` string to a live composite connection, when possible. */
export function matchConnectionForApproval(
  approval: Pick<Approval, "target">,
  connections: readonly ConnectionView[],
): ConnectionView | null {
  const target = approval.target.trim().toLowerCase();
  if (!target || connections.length === 0) return null;

  const exact = connections.find(
    (c) => target === c.id.toLowerCase() || (c.account ? target === c.account.toLowerCase() : false) || target === c.label.toLowerCase(),
  );
  if (exact) return exact;

  return (
    connections.find(
      (c) =>
        target.startsWith(`${c.id.toLowerCase()}:`) ||
        target.includes(c.id.toLowerCase()) ||
        (c.connector.length > 2 && target.includes(c.connector.toLowerCase())),
    ) ?? null
  );
}

/** Matches an approval's `kind` to the corresponding action group on a connection. */
export function matchActionGroup(approval: Pick<Approval, "kind">, connection: ConnectionView): ConnectionGroupView | null {
  const kind = approval.kind.toLowerCase();
  const direct = connection.groups.find((g) => g.id.toLowerCase() === kind);
  if (direct) return direct;

  if (kind === "post" || kind === "send" || kind === "as_owner") {
    return connection.groups.find((g) => g.id === "send" || g.id === "post" || g.id === "write") ?? null;
  }
  if (kind === "create" || kind === "merge" || kind === "deploy") {
    return connection.groups.find((g) => g.id === "write") ?? null;
  }
  return null;
}
