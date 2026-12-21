import type {
  AgentBrainView,
  AgentBrainWrite,
  ComputePolicyView,
  ComputePolicyWrite,
  SpaceComputeView,
  SpaceComputeWrite,
} from "@/api/types.ts";
import { emitCompute, getComputeSnapshot, syncComputeOwner } from "./computeStore.ts";
import { ownerOf, type ProvidersSource } from "./providersStore.ts";

export const PREVIEW_POLICIES: ComputePolicyView[] = [
  {
    id: "default-balanced",
    label: "Balanced fallback",
    tiers: [
      {
        priority: 0,
        target: {
          device: "server",
          instanceId: "primary",
          driver: "claude",
          continuationFamily: "claude",
          model: "claude-sonnet-4-5",
          costClass: "included_quota",
          supportsNativeSwarm: true,
          supportsGuardedGate: true,
        },
      },
      {
        priority: 1,
        target: {
          device: "server",
          instanceId: "codex-backup",
          driver: "codex",
          continuationFamily: "codex:gpt",
          model: "gpt-5.4",
          costClass: "included_quota",
          supportsNativeSwarm: false,
          supportsGuardedGate: true,
        },
      },
    ],
    maxCooldownMs: 3_600_000,
    allowCrossProviderHandoff: true,
    createdAt: "2026-12-18T10:00:00Z",
    updatedAt: "2026-12-18T10:00:00Z",
  },
];

export function previewSpaceCompute(spaceId: number): SpaceComputeView {
  return {
    spaceId,
    grants: [{ device: "server", instanceId: "primary" }],
    explicitGrants: spaceId !== 1,
    defaultChatPolicyId: "default-balanced",
    workerPolicies: { coding: "default-balanced" },
  };
}

export function previewAgentBrain(agentId: string): AgentBrainView {
  return {
    agentId,
    primary: PREVIEW_POLICIES[0]!.tiers[0]!.target,
    policyId: "default-balanced",
    options: { effort: "medium" },
    work: null,
    workOptions: {},
    lowEffortEvents: false,
    strictProvider: false,
    mode: "auto-edits",
  };
}

export async function saveComputePolicy(src: ProvidersSource, write: ComputePolicyWrite, existingId?: string): Promise<ComputePolicyView> {
  const owner = ownerOf(src);
  syncComputeOwner(owner);
  const c = src.preview ? null : src.client;
  const saved: ComputePolicyView = c
    ? existingId
      ? await c.upsertComputePolicy(existingId, write)
      : await c.createComputePolicy(write)
    : {
        id: existingId ?? (write.id?.trim() || write.label.toLowerCase().replace(/[^a-z0-9]+/g, "-")),
        label: write.label,
        tiers: write.tiers,
        maxCooldownMs: write.maxCooldownMs ?? 3_600_000,
        allowCrossProviderHandoff: write.allowCrossProviderHandoff,
        createdAt: new Date().toISOString(),
        updatedAt: new Date().toISOString(),
      };
  const snap = getComputeSnapshot();
  if (snap.owner === owner) {
    const exists = snap.policies.some((p) => p.id === saved.id);
    emitCompute({
      policies: exists ? snap.policies.map((p) => (p.id === saved.id ? saved : p)) : [...snap.policies, saved],
      policiesLoaded: true,
    });
  }
  return saved;
}

export async function removeComputePolicy(src: ProvidersSource, id: string): Promise<void> {
  const owner = ownerOf(src);
  syncComputeOwner(owner);
  const c = src.preview ? null : src.client;
  if (c) await c.deleteComputePolicy(id);
  const snap = getComputeSnapshot();
  if (snap.owner === owner) {
    emitCompute({ policies: snap.policies.filter((p) => p.id !== id) });
  }
}

export async function saveSpaceCompute(src: ProvidersSource, spaceId: number, write: SpaceComputeWrite): Promise<SpaceComputeView> {
  const owner = ownerOf(src);
  syncComputeOwner(owner);
  const c = src.preview ? null : src.client;
  const saved: SpaceComputeView = c
    ? await c.putSpaceCompute(spaceId, write)
    : {
        spaceId,
        grants: write.grants ?? [],
        explicitGrants: (write.grants ?? []).length > 0,
        defaultChatPolicyId: write.defaultChatPolicyId ?? null,
        workerPolicies: write.workerPolicies ?? {},
        updatedAt: new Date().toISOString(),
      };
  const snap = getComputeSnapshot();
  if (snap.owner === owner) {
    emitCompute({
      spaceCompute: { ...snap.spaceCompute, [spaceId]: saved },
      spaceComputeAt: { ...snap.spaceComputeAt, [spaceId]: Date.now() },
    });
  }
  return saved;
}

export async function saveAgentBrain(src: ProvidersSource, agentId: string, write: AgentBrainWrite): Promise<AgentBrainView> {
  const owner = ownerOf(src);
  syncComputeOwner(owner);
  const c = src.preview ? null : src.client;
  const snap = getComputeSnapshot();
  const prev = snap.agentBrains[agentId];
  const saved: AgentBrainView = c
    ? await c.putAgentBrain(agentId, write)
    : {
        agentId,
        primary: write.primary ?? null,
        policyId: write.policyId ?? null,
        options: write.options ?? {},
        work: write.work !== undefined ? write.work : (prev?.work ?? null),
        workOptions: write.workOptions ?? prev?.workOptions ?? {},
        lowEffortEvents: write.lowEffortEvents ?? prev?.lowEffortEvents ?? false,
        strictProvider: write.strictProvider ?? prev?.strictProvider ?? false,
        mode: write.mode ?? null,
        updatedAt: new Date().toISOString(),
      };
  if (snap.owner === owner) {
    emitCompute({
      agentBrains: { ...snap.agentBrains, [agentId]: saved },
      agentBrainAt: { ...snap.agentBrainAt, [agentId]: Date.now() },
    });
  }
  return saved;
}
