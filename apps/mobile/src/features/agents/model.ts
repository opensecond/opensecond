import type { ChannelKind, Policy, TrustedRequester } from "@/api";

/** Fixed-core action kinds that always remain strictly owner-only. */
export const FIXED_CORE_KINDS = ["payment", "credential", "secret", "account_security", "as_owner"] as const;

/** Configurable non-fixed-core action kinds. */
export const CONFIGURABLE_KINDS = ["post", "send", "merge", "deploy", "create", "other"] as const;

export type PolicyTarget = { mode: "owner" } | { mode: "none" } | { mode: "external"; approvers: string[] };

export function isFixedCoreKind(kind: string): boolean {
  return (FIXED_CORE_KINDS as readonly string[]).includes(kind);
}

/** Resolves the effective policy target for `kind`, defaulting to `"owner"`. */
export function policyTarget(policies: readonly Policy[], kind: string): PolicyTarget {
  if (isFixedCoreKind(kind)) return { mode: "owner" };
  const match = policies.find((item) => item.kind === kind);
  if (!match) return { mode: "owner" };
  if (match.approvers && match.approvers.length > 0) {
    return { mode: "external", approvers: [...match.approvers] };
  }
  const trimmed = (match.approver ?? "").trim();
  if (trimmed === "" || trimmed === "owner") return { mode: "owner" };
  if (trimmed === "none") return { mode: "none" };
  if (!trimmed.includes(",")) return { mode: "external", approvers: [trimmed] };
  const parts = trimmed
    .split(",")
    .map((id) => id.trim())
    .filter((id) => id !== "");
  return parts.length > 0 ? { mode: "external", approvers: parts } : { mode: "owner" };
}

/** Sets `kind` to `"owner"` or `"none"` while preserving other configurable kinds and locking fixed-core kinds. */
export function setPolicyMode(policies: readonly Policy[], kind: string, mode: "owner" | "none"): Policy[] {
  const rest = policies.filter((item) => item.kind !== kind && !isFixedCoreKind(item.kind));
  if (isFixedCoreKind(kind) || mode === "owner") return rest;
  return [...rest, { kind, approver: "none" }];
}

/** Toggles an external `approverId` on `kind` between owner, single approver, and multi-approver policies. */
export function togglePolicyApprover(policies: readonly Policy[], kind: string, approverId: string): Policy[] {
  const rest = policies.filter((item) => item.kind !== kind && !isFixedCoreKind(item.kind));
  if (isFixedCoreKind(kind)) return rest;
  const current = policyTarget(policies, kind);
  const existing = current.mode === "external" ? current.approvers : [];
  const next = existing.includes(approverId) ? existing.filter((id) => id !== approverId) : [...existing, approverId];
  if (next.length === 0) return rest;
  const [single] = next;
  if (next.length === 1 && single !== undefined) return [...rest, { kind, approver: single }];
  return [...rest, { kind, approver: "", approvers: next }];
}

/** Trusted requesters bound to `agentId`. */
export function requestersForAgent(all: readonly TrustedRequester[], agentId: string): TrustedRequester[] {
  return all.filter((row) => row.agent === agentId);
}

/** Adds or replaces one verified trusted requester for `agentId` without altering other agents' rows. */
export function upsertAgentRequester(
  all: readonly TrustedRequester[],
  input: {
    agent: string;
    requester: string;
    channelKind: ChannelKind;
    workspace?: string;
    user: string;
  },
): TrustedRequester[] {
  const requester = input.requester.trim();
  const user = input.user.trim();
  const workspace = input.workspace?.trim() ? input.workspace.trim() : undefined;
  const kept = all.filter(
    (row) =>
      !(
        row.agent === input.agent &&
        row.channel_kind === input.channelKind &&
        (row.workspace ?? undefined) === workspace &&
        row.user === user
      ),
  );
  return [
    ...kept,
    {
      requester,
      agent: input.agent,
      channel_kind: input.channelKind,
      ...(workspace ? { workspace } : {}),
      user,
    },
  ];
}

/** Removes one trusted requester entry from `all` without mutating other rows. */
export function removeAgentRequester(all: readonly TrustedRequester[], target: TrustedRequester): TrustedRequester[] {
  let removed = false;
  return all.filter((row) => {
    if (
      !removed &&
      row.requester === target.requester &&
      row.agent === target.agent &&
      row.channel_kind === target.channel_kind &&
      row.workspace === target.workspace &&
      row.user === target.user
    ) {
      removed = true;
      return false;
    }
    return true;
  });
}
