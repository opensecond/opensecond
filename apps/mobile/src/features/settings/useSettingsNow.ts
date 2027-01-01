import { accountConfig } from "@/config/account";
import { savedLine } from "@/features/ember/credentials";
import { customEmberName } from "@/features/ember/name";
import { defaultLine } from "@/features/ember/picker";
import { usePluginEnabled } from "@/plugins";
import { usePrefs, useSession } from "@/state/hooks";
import {
  useAgentProvider,
  useOpenSecondState,
  useEnvironments,
  useFacts,
  usePicker,
  usePlugins,
  usePools,
  useProviderPreferences,
  useProviders,
  useSwitches,
} from "@/state/queries";
import { currentTheme } from "@/state/theme";
import { useTheme } from "@/theme";
import type { Now } from "./entries";

/** How the things Settings speaks of stand now, from what the app has fetched: Settings' front door and group screens read it. */
export function useSettingsNow(): Now {
  const signedIn = useSession((s) => s.status === "signedIn");
  const self = useSession((s) => s.device);
  const state = useOpenSecondState();
  const provider = useAgentProvider(signedIn);
  const providers = useProviders(signedIn);
  const pools = usePools(signedIn);
  const picker = usePicker(1, signedIn);
  const preferences = useProviderPreferences(signedIn);
  const memoryEnabled = usePluginEnabled("memory");
  const facts = useFacts(memoryEnabled);
  const switches = useSwitches();
  const plugins = usePlugins();
  const environments = useEnvironments();
  const { scheme } = useTheme();
  const cache = usePrefs((s) => s.themeCache);
  const local = usePrefs((s) => s.theme);
  const showAgents = usePrefs((s) => s.showAgents);
  const agentsPlace = usePrefs((s) => s.agentsPlace);
  const sessionDetails = usePrefs((s) => s.sessionDetails);
  const appearance = currentTheme({ themeCache: cache, theme: local }).choice.appearance;
  const devices = state.data?.auth?.devices;
  const sources = (environments.data?.groups ?? []).flatMap((g) => g.items).filter((e) => e.group === "connections");
  const poolCount = pools.data?.pools.length;
  const activePoolCount = pools.data?.pools.filter((p) => p.enabled).length ?? 0;
  const poolsLine =
    poolCount === undefined
      ? undefined
      : poolCount === 0
        ? "No failover pools yet"
        : `${poolCount} failover ${poolCount === 1 ? "pool" : "pools"} · ${activePoolCount} active`;
  const providerCount = providers.data?.instances.length;
  const savedProvider = provider.data ? savedLine(provider.data) : undefined;
  const builtinPlugins = (plugins.data?.plugins ?? []).filter((plugin) => (plugin.source ?? "builtin") === "builtin");
  const pluginsTotal = plugins.data ? builtinPlugins.length : undefined;
  const pluginsEnabled = plugins.data ? builtinPlugins.filter((plugin) => plugin.enabled).length : undefined;
  return {
    onDuty: state.data?.on ?? false,
    emberName: customEmberName(state.data),
    working: (state.data?.on ?? false) && (state.data?.busy ?? false),
    jobs: (state.data?.tasks ?? []).filter((job) => job.status === "running").length,
    provider:
      savedProvider ??
      (providerCount !== undefined ? `${providerCount} ${providerCount === 1 ? "provider" : "providers"} configured` : undefined),
    pools: poolsLine,
    model: preferences.data ? defaultLine(picker.data, preferences.data.defaultChat) : undefined,
    facts: facts.data?.facts.length,
    lessons: facts.data?.trials?.length ?? 0,
    dark: scheme === "dark",
    appearance: appearance === "light" || appearance === "dark" ? appearance : "system",
    devices: devices?.length,
    otherDevices: (devices ?? []).some((d) => d.id !== self),
    signedIn,
    failingTools: (switches.data?.mcp ?? []).filter((m) => m.on && m.state === "failed").map((m) => m.name),
    sourcesToFix: sources.filter((e) => e.state === "warn" || e.state === "down").map((e) => e.name),
    sourcesOn: sources.filter((e) => e.state === "ok").length,
    pluginsEnabled,
    pluginsTotal,
    hasAccount: accountConfig !== null,
    showAgents,
    agentsPlace,
    sessionDetails,
    busySendMode: state.data?.busySendMode ?? "queue",
    showContextIndicator: state.data?.showContextIndicator ?? true,
  };
}
