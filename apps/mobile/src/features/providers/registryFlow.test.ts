import { QueryClient } from "@tanstack/react-query";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Approval, ProvidersPage, RegistryInstallReply } from "@/api";
import { queryKeys } from "@/state/query";
import { runWithInstallApproval, useAcpRegistry, useInstallRegistryProvider, useUpdateRegistryProvider } from "@/state/queries";
import { demoProviders, demoRegistryInstance } from "./fixtures";

const mocks = vi.hoisted(() => ({
  client: undefined as unknown as QueryClient,
  hasServer: true,
  installRegistry: vi.fn(),
  updateRegistry: vi.fn(),
  registry: vi.fn(),
  decide: vi.fn(),
}));

vi.mock("react-native", () => ({
  AppState: { currentState: "active" },
}));

vi.mock("@/log", () => ({
  inBackground: vi.fn(),
}));

vi.mock("@/push/native", () => ({
  syncRoomNotificationChannels: vi.fn(async () => undefined),
  syncRoomNotificationChannelsFromState: vi.fn(async () => undefined),
}));

vi.mock("@/features/diary/store", () => ({
  isOlderServer: () => false,
}));

vi.mock("./hooks", () => ({}));

vi.mock("@/state/hooks", () => ({
  usePrefs: (sel: (s: { room: number }) => unknown) => sel({ room: 1 }),
  useServerInUse: () => "http://opensecond.test",
  useSession: (sel: (s: { status: string; serverUrl: string | null }) => unknown) =>
    sel({ status: mocks.hasServer ? "ready" : "starting", serverUrl: mocks.hasServer ? "http://opensecond.test" : null }),
}));

vi.mock("@/services", () => ({
  api: {
    providers: {
      registry: mocks.registry,
      installRegistry: mocks.installRegistry,
      updateRegistry: mocks.updateRegistry,
    },
    approvals: {
      decide: mocks.decide,
    },
  },
  chatStore: { getState: () => ({}) },
  connectionStore: { getState: () => ({}) },
  diaryStore: { getState: () => ({}) },
  liveStore: { getState: () => ({}) },
  prefsStore: { getState: () => ({}) },
  roomNotificationsStore: { getState: () => ({}) },
  sessionStore: { getState: () => ({}) },
  talkStore: { getState: () => ({}) },
  themeStore: { getState: () => ({}) },
}));

vi.mock("@tanstack/react-query", async () => {
  const actual = await vi.importActual<typeof import("@tanstack/react-query")>("@tanstack/react-query");
  return {
    ...actual,
    useQueryClient: () => mocks.client,
    useQuery: <T>(opts: T) => opts,
    useMutation: <T>(opts: T) => opts,
  };
});

const approval: Approval = {
  id: 55,
  agent: "main",
  kind: "install_agent",
  target: "Home (PC)",
  summary: "Install Amp v0.13.0",
  payloadHash: "ab".repeat(32),
  approver: "owner",
  waitsOnOwner: true,
  state: "pending",
  createdAt: "2026-12-10T10:00:00Z",
};

interface MutationOpts<TVars, TData> {
  mutationFn: (vars: TVars) => Promise<TData>;
  onSuccess?: (data: TData, vars: TVars) => void;
  onSettled?: () => Promise<unknown>;
}

interface QueryOpts<TData> {
  queryKey: readonly unknown[];
  queryFn: (ctx: { signal: AbortSignal }) => Promise<TData>;
  enabled: boolean;
}

describe("ACP registry query and Proof-gated install/update mutations", () => {
  beforeEach(() => {
    mocks.client = new QueryClient();
    mocks.installRegistry.mockReset();
    mocks.updateRegistry.mockReset();
    mocks.registry.mockReset();
    mocks.decide.mockReset();
    mocks.hasServer = true;
  });

  it("configures useAcpRegistry with normalized key, enabled flag, and api call", async () => {
    const opts = useAcpRegistry({ q: "  amp  ", device: "Home (PC)", limit: 20 }, true) as unknown as QueryOpts<unknown>;
    expect(opts.queryKey).toEqual(queryKeys.acpRegistry({ q: "amp", device: "Home (PC)", limit: 20 }));
    expect(opts.enabled).toBe(true);
    const controller = new AbortController();
    mocks.registry.mockResolvedValueOnce({ agents: [], total: 0 });
    await opts.queryFn({ signal: controller.signal });
    expect(mocks.registry).toHaveBeenCalledWith({ q: "amp", device: "Home (PC)", limit: 20 }, controller.signal);
  });

  it("handles approval_required -> owner approval -> retry and updates providers + picker caches on install", async () => {
    mocks.client.setQueryData(queryKeys.providers, demoProviders);
    mocks.installRegistry
      .mockResolvedValueOnce({ status: "approval_required", approval } satisfies RegistryInstallReply)
      .mockResolvedValueOnce({ status: "installed", instance: demoRegistryInstance } satisfies RegistryInstallReply);
    mocks.decide.mockResolvedValueOnce({ ...approval, state: "approved" });

    const mutation = useInstallRegistryProvider() as unknown as MutationOpts<
      { device: string; request: { agentId: string; version: string; sandbox: "auto" } },
      typeof demoRegistryInstance
    >;
    const made = await mutation.mutationFn({
      device: "Home (PC)",
      request: { agentId: "amp-acp", version: "0.13.0", sandbox: "auto" },
    });

    expect(made).toEqual(demoRegistryInstance);
    expect(mocks.decide).toHaveBeenCalledWith(55, "approve", approval.payloadHash);
    expect(mocks.installRegistry).toHaveBeenNthCalledWith(1, "Home (PC)", {
      agentId: "amp-acp",
      version: "0.13.0",
      sandbox: "auto",
    });
    expect(mocks.installRegistry).toHaveBeenNthCalledWith(2, "Home (PC)", {
      agentId: "amp-acp",
      version: "0.13.0",
      sandbox: "auto",
      approvalId: 55,
    });

    mutation.onSuccess?.(made, { device: "Home (PC)", request: { agentId: "amp-acp", version: "0.13.0", sandbox: "auto" } });
    const cached = mocks.client.getQueryData<ProvidersPage>(queryKeys.providers)!;
    expect(cached.instances).toHaveLength(demoProviders.instances.length + 1);
    expect(cached.instances.at(-1)).toEqual(demoRegistryInstance);

    const invalidateSpy = vi.spyOn(mocks.client, "invalidateQueries");
    await mutation.onSettled?.();
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: queryKeys.providers });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: queryKeys.pools });
  });

  it("handles approval_required -> owner approval -> retry and replaces existing instance on update", async () => {
    const initialPage: ProvidersPage = {
      ...demoProviders,
      instances: [...demoProviders.instances, demoRegistryInstance],
    };
    const updatedInstance = {
      ...demoRegistryInstance,
      health: { ...demoRegistryInstance.health, version: "0.13.0" },
      registry: { ...demoRegistryInstance.registry!, installedVersion: "0.13.0", updateAvailable: false },
    };
    mocks.client.setQueryData(queryKeys.providers, initialPage);
    mocks.updateRegistry
      .mockResolvedValueOnce({ status: "approval_required", approval } satisfies RegistryInstallReply)
      .mockResolvedValueOnce({ status: "installed", instance: updatedInstance } satisfies RegistryInstallReply);
    mocks.decide.mockResolvedValueOnce({ ...approval, state: "approved" });

    const mutation = useUpdateRegistryProvider() as unknown as MutationOpts<
      { device: string; id: string; request: { version: string; sandbox: "bwrap" } },
      typeof updatedInstance
    >;
    const updated = await mutation.mutationFn({
      device: "Home (PC)",
      id: "amp-acp",
      request: { version: "0.13.0", sandbox: "bwrap" },
    });

    expect(updated).toEqual(updatedInstance);
    expect(mocks.decide).toHaveBeenCalledWith(55, "approve", approval.payloadHash);
    expect(mocks.updateRegistry).toHaveBeenNthCalledWith(2, "Home (PC)", "amp-acp", {
      version: "0.13.0",
      sandbox: "bwrap",
      approvalId: 55,
    });

    mutation.onSuccess?.(updated, { device: "Home (PC)", id: "amp-acp", request: { version: "0.13.0", sandbox: "bwrap" } });
    const cached = mocks.client.getQueryData<ProvidersPage>(queryKeys.providers)!;
    expect(cached.instances).toHaveLength(initialPage.instances.length);
    expect(cached.instances.find((i) => i.id === "amp-acp")?.registry?.updateAvailable).toBe(false);

    const invalidateSpy = vi.spyOn(mocks.client, "invalidateQueries");
    await mutation.onSettled?.();
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: queryKeys.providers });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: queryKeys.pools });
  });

  it("fails closed when approval details are missing or retry does not install", async () => {
    await expect(
      runWithInstallApproval(
        async () => ({ status: "approval_required", approval: null }),
        async () => undefined,
        {},
      ),
    ).rejects.toThrow(/requires owner approval/i);

    await expect(
      runWithInstallApproval(
        async () => ({ status: "approval_required", approval }),
        async () => undefined,
        {},
      ),
    ).rejects.toThrow(/did not complete/i);
  });
});
