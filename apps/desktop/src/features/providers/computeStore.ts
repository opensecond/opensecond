import { useSyncExternalStore } from "react";
import type { AgentBrainView, ComputePolicyView, SpaceComputeView } from "@/api/types.ts";
import { ownerOf, type ProvidersSource } from "./providersStore.ts";

export interface ComputeSnapshot {
  owner: unknown;
  policies: ComputePolicyView[];
  policiesLoaded: boolean;
  policiesLoading: boolean;
  policiesError: string | null;
  policiesAt: number;
  spaceCompute: Record<number, SpaceComputeView>;
  spaceComputeLoading: Record<number, boolean>;
  spaceComputeAt: Record<number, number>;
  agentBrains: Record<string, AgentBrainView>;
  agentBrainLoading: Record<string, boolean>;
  agentBrainAt: Record<string, number>;
}

const EMPTY: ComputeSnapshot = {
  owner: null,
  policies: [],
  policiesLoaded: false,
  policiesLoading: false,
  policiesError: null,
  policiesAt: 0,
  spaceCompute: {},
  spaceComputeLoading: {},
  spaceComputeAt: {},
  agentBrains: {},
  agentBrainLoading: {},
  agentBrainAt: {},
};

let snapshot = EMPTY;
const listeners = new Set<() => void>();
const errMsg = (e: unknown, fb: string) => (e instanceof Error ? e.message : fb);
const loadActions = () => import("./computeActions.ts");

export function getComputeSnapshot(): ComputeSnapshot {
  return snapshot;
}

export function emitCompute(next: Partial<ComputeSnapshot>): void {
  snapshot = { ...snapshot, ...next };
  for (const l of listeners) l();
}

export function syncComputeOwner(owner: unknown): void {
  if (snapshot.owner !== owner) snapshot = { ...EMPTY, owner };
}

export function useCompute(src: ProvidersSource): ComputeSnapshot {
  const snap = useSyncExternalStore(
    (l) => (listeners.add(l), () => listeners.delete(l)),
    () => snapshot,
  );
  return snap.owner && snap.owner === ownerOf(src) ? snap : EMPTY;
}

export function resetComputeStore(): void {
  snapshot = EMPTY;
  for (const l of listeners) l();
}

export function loadComputePolicies(src: ProvidersSource, maxAgeMs = 60_000): void {
  const owner = ownerOf(src);
  if (!owner) return;
  if (snapshot.owner === owner && (snapshot.policiesLoading || (snapshot.policiesLoaded && Date.now() - snapshot.policiesAt < maxAgeMs))) {
    return;
  }
  syncComputeOwner(owner);
  if (src.preview || !src.client) {
    loadActions()
      .then((m) => {
        if (snapshot.owner !== owner) return;
        emitCompute({
          owner,
          policies: m.PREVIEW_POLICIES,
          policiesLoaded: true,
          policiesLoading: false,
          policiesError: null,
          policiesAt: Date.now(),
        });
      })
      .catch(() => undefined);
    return;
  }
  if (typeof src.client.listComputePolicies !== "function") {
    emitCompute({ owner, policiesLoaded: true, policiesLoading: false, policiesAt: Date.now() });
    return;
  }
  emitCompute({ owner, policiesLoading: true, policiesError: null });
  Promise.resolve()
    .then(() => src.client!.listComputePolicies())
    .then(
      (page) => {
        if (snapshot.owner !== owner) return;
        emitCompute({
          policies: Array.isArray(page?.policies) ? page.policies : [],
          policiesLoaded: true,
          policiesLoading: false,
          policiesAt: Date.now(),
        });
      },
      (e: unknown) => {
        if (snapshot.owner !== owner) return;
        emitCompute({
          policiesLoading: false,
          policiesLoaded: true,
          policiesAt: Date.now(),
          policiesError: errMsg(e, "Could not load policies"),
        });
      },
    );
}

export function loadSpaceCompute(src: ProvidersSource, spaceId: number, maxAgeMs = 60_000): void {
  const owner = ownerOf(src);
  if (!owner || spaceId < 1) return;
  if (
    snapshot.owner === owner &&
    (snapshot.spaceComputeLoading[spaceId] ||
      (snapshot.spaceCompute[spaceId] && Date.now() - (snapshot.spaceComputeAt[spaceId] ?? 0) < maxAgeMs))
  ) {
    return;
  }
  syncComputeOwner(owner);
  if (src.preview || !src.client) {
    loadActions()
      .then((m) => {
        if (snapshot.owner !== owner) return;
        emitCompute({
          spaceCompute: { ...snapshot.spaceCompute, [spaceId]: m.previewSpaceCompute(spaceId) },
          spaceComputeLoading: { ...snapshot.spaceComputeLoading, [spaceId]: false },
          spaceComputeAt: { ...snapshot.spaceComputeAt, [spaceId]: Date.now() },
        });
      })
      .catch(() => undefined);
    return;
  }
  if (typeof src.client.getSpaceCompute !== "function") return;
  emitCompute({ spaceComputeLoading: { ...snapshot.spaceComputeLoading, [spaceId]: true } });
  Promise.resolve()
    .then(() => src.client!.getSpaceCompute(spaceId))
    .then(
      (view) => {
        if (snapshot.owner !== owner || !view) return;
        emitCompute({
          spaceCompute: { ...snapshot.spaceCompute, [spaceId]: view },
          spaceComputeLoading: { ...snapshot.spaceComputeLoading, [spaceId]: false },
          spaceComputeAt: { ...snapshot.spaceComputeAt, [spaceId]: Date.now() },
        });
      },
      () => {
        if (snapshot.owner !== owner) return;
        emitCompute({
          spaceComputeLoading: { ...snapshot.spaceComputeLoading, [spaceId]: false },
          spaceComputeAt: { ...snapshot.spaceComputeAt, [spaceId]: Date.now() },
        });
      },
    );
}

export function loadAgentBrain(src: ProvidersSource, agentId: string, maxAgeMs = 60_000): void {
  const owner = ownerOf(src);
  if (!owner || !agentId) return;
  if (
    snapshot.owner === owner &&
    (snapshot.agentBrainLoading[agentId] ||
      (snapshot.agentBrains[agentId] && Date.now() - (snapshot.agentBrainAt[agentId] ?? 0) < maxAgeMs))
  ) {
    return;
  }
  syncComputeOwner(owner);
  if (src.preview || !src.client) {
    loadActions()
      .then((m) => {
        if (snapshot.owner !== owner) return;
        emitCompute({
          agentBrains: { ...snapshot.agentBrains, [agentId]: m.previewAgentBrain(agentId) },
          agentBrainLoading: { ...snapshot.agentBrainLoading, [agentId]: false },
          agentBrainAt: { ...snapshot.agentBrainAt, [agentId]: Date.now() },
        });
      })
      .catch(() => undefined);
    return;
  }
  if (typeof src.client.getAgentBrain !== "function") return;
  emitCompute({ agentBrainLoading: { ...snapshot.agentBrainLoading, [agentId]: true } });
  Promise.resolve()
    .then(() => src.client!.getAgentBrain(agentId))
    .then(
      (view) => {
        if (snapshot.owner !== owner || !view) return;
        emitCompute({
          agentBrains: { ...snapshot.agentBrains, [agentId]: view },
          agentBrainLoading: { ...snapshot.agentBrainLoading, [agentId]: false },
          agentBrainAt: { ...snapshot.agentBrainAt, [agentId]: Date.now() },
        });
      },
      () => {
        if (snapshot.owner !== owner) return;
        emitCompute({
          agentBrainLoading: { ...snapshot.agentBrainLoading, [agentId]: false },
          agentBrainAt: { ...snapshot.agentBrainAt, [agentId]: Date.now() },
        });
      },
    );
}
