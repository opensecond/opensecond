import { useEffect, useMemo, useState } from "react";
import { Alert, Pressable, ScrollView, StyleSheet, Switch, View, useWindowDimensions } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import Svg, { Path } from "react-native-svg";
import type { Agent, AgentBrainView, ConnectionView, ProviderInstance, SpaceComputeView } from "@/api";
import { LivingHairBot } from "@/features/chat/LivingHairBot";
import { inBackground } from "@/log";
import type { RootScreenProps } from "@/navigation/types";
import { useAgent, useAgentBrain, useAgentInfo, useProviders, useUpdateAgentBrain, useUpdateAgentInfo } from "@/state/queries";
import { useConnections, useShareProviderToSpace, useSpaceComputes, useSpaces } from "@/state/spaces";
import { useTheme } from "@/theme";
import { ErrorState, GlassCircle, Loading, Text, castRoleFor } from "@/ui";
import { formatUsdFromCents } from "./agentInfoModel";
import {
  DIAL_PROVIDERS,
  DIAL_PROVIDER_LABEL,
  buildDialBrainWrite,
  buildSpaceAccountView,
  deriveDialStateFromBrain,
  providerHasAccountInSpace,
  resolveDialCatalog,
  upsertPreferredAccount,
  type DialAccountInfo,
  type DialProvider,
  type ShareableAccountOption,
  type SpaceAccountView,
  type SpaceDescriptor,
} from "./modelPickerDial";
import { ProviderAccountSheet } from "./ProviderAccountSheet";
import { QuickToDeepDial } from "./QuickToDeepDial";
import { MonthlyLimitSheet } from "./TeammateSecondarySheets";

const SUN = "#FFB84D";
const SUN_INK = "#1B1712";
const ICON_TINT = "#A08C70";

function ProviderIcon({ provider, color }: { provider: DialProvider; color: string }) {
  if (provider === "auto") {
    return (
      <Svg width={20} height={20} viewBox="0 0 24 24" fill="none">
        <Path
          d="M12 3.5 14 10l6.5 2-6.5 2-2 6.5-2-6.5L3.5 12 10 10Z"
          stroke={color}
          strokeWidth={2}
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      </Svg>
    );
  }
  if (provider === "gemini") {
    return (
      <Svg width={20} height={20} viewBox="0 0 24 24" fill={ICON_TINT}>
        <Path d="M12 2c.6 5.2 4.8 9.4 10 10-5.2.6-9.4 4.8-10 10-.6-5.2-4.8-9.4-10-10 5.2-.6 9.4-4.8 10-10Z" />
      </Svg>
    );
  }
  if (provider === "claude") {
    return (
      <Svg width={20} height={20} viewBox="0 0 24 24" fill={ICON_TINT}>
        <Path d="M12 2.5l1.1 6.7 5.6-4.1-3.3 6 6.1 1.4-6.1 1.4 3.3 6-5.6-4.1L12 21.5l-1.1-6.7-5.6 4.1 3.3-6-6.1-1.4 6.1-1.4-3.3-6 5.6 4.1L12 2.5Z" />
      </Svg>
    );
  }
  return (
    <Svg
      width={20}
      height={20}
      viewBox="0 0 24 24"
      fill="none"
      stroke={ICON_TINT}
      strokeWidth={1.9}
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <Path d="M12 4.5a4 4 0 0 1 3.5 2.1 4 4 0 0 1 3.7 4 4 4 0 0 1-1.4 3.1 4 4 0 0 1-3.3 5.8 4 4 0 0 1-3.5-2.1 4 4 0 0 1-3.7-4 4 4 0 0 1 1.4-3.1A4 4 0 0 1 12 4.5Z" />
    </Svg>
  );
}

function PlusBadge() {
  return (
    <View style={styles.plusBadge}>
      <Svg width={9} height={9} viewBox="0 0 24 24" fill="none">
        <Path d="M12 5v14M5 12h14" stroke={SUN_INK} strokeWidth={3.6} strokeLinecap="round" />
      </Svg>
    </View>
  );
}

function ChevronRight({ color }: { color: string }) {
  return (
    <Svg width={17} height={17} viewBox="0 0 24 24" fill="none">
      <Path d="m9 6 6 6-6 6" stroke={color} strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" />
    </Svg>
  );
}

export interface AgentThinkingContentProps {
  agentId: string;
  agentName: string;
  provider: DialProvider;
  stop: 0 | 1 | 2 | 3 | 4;
  goDeeperInThreads: boolean;
  monthlyLimitLabel: string;
  instances: readonly ProviderInstance[];
  accountView: SpaceAccountView;
  missingProviders?: Readonly<Partial<Record<Exclude<DialProvider, "auto">, boolean>>>;
  busy?: boolean;
  onBack: () => void;
  onChangeStop: (stop: 0 | 1 | 2 | 3 | 4) => void;
  onSelectProvider: (provider: DialProvider) => void;
  onToggleGoDeeper: (value: boolean) => void;
  onOpenAccountSheet: () => void;
  onOpenMonthlyLimit: () => void;
  onUseAutoForNow: () => void;
  onSignIn: () => void;
}

/**
 * Pure presentation of Model Picker Option C ("One dial") with full Evening Dark & Morning Light
 * parity across small and large iPhones.
 */
export function AgentThinkingContent({
  agentId,
  agentName,
  provider,
  stop,
  goDeeperInThreads,
  monthlyLimitLabel,
  instances,
  accountView,
  missingProviders = {},
  busy = false,
  onBack,
  onChangeStop,
  onSelectProvider,
  onToggleGoDeeper,
  onOpenAccountSheet,
  onOpenMonthlyLimit,
  onUseAutoForNow,
  onSignIn,
}: AgentThinkingContentProps) {
  const { scheme } = useTheme();
  const insets = useSafeAreaInsets();
  const { height } = useWindowDimensions();
  const isDark = scheme === "dark";
  const compact = height <= 760;

  const palette = isDark
    ? {
        bg: "#0C0B0A",
        card: "#1B1916",
        ink: "#F5F2EC",
        muted: "#B2ABA1",
        faint: "#8F887E",
        line: "rgba(255, 248, 238, 0.1)",
        well: "rgba(255, 248, 238, 0.08)",
        on: "#3A342D",
        bar: "rgba(245, 242, 236, 0.34)",
      }
    : {
        bg: "#F8F6F2",
        card: "#FFFFFF",
        ink: "#1B1712",
        muted: "#645B50",
        faint: "#7A7065",
        line: "rgba(40, 28, 12, 0.09)",
        well: "rgba(40, 28, 12, 0.07)",
        on: "#FFFFFF",
        bar: "rgba(27, 23, 18, 0.28)",
      };

  const catalog = resolveDialCatalog(provider, stop, instances);
  const stuck = accountView.stuck;
  const botSize = compact ? 92 : 128;
  const isMain = agentId === "main";
  const role = castRoleFor({ id: agentId, name: agentName, lead: isMain });

  return (
    <View testID="agent-thinking-screen" style={[styles.screen, { backgroundColor: palette.bg }]}>
      <ScrollView
        contentContainerStyle={{
          paddingTop: Math.max(insets.top, 12) + 4,
          paddingBottom: Math.max(insets.bottom, 16) + 22,
        }}
        showsVerticalScrollIndicator={false}
      >
        <View style={styles.topBar}>
          <GlassCircle icon="chevron-back" label="Back" onPress={onBack} />
          <Text numberOfLines={1} style={[styles.headerTitle, { color: palette.ink }]}>
            {`How ${agentName} thinks`}
          </Text>
          <View style={styles.headerSpacer} />
        </View>

        <View style={[styles.heroFace, { marginTop: compact ? 6 : 20 }]}>
          <LivingHairBot role={role} name={agentName} size={botSize} orbSize={botSize} still={Boolean(stuck)} testID="thinking-hero-bot" />
        </View>

        <View style={[styles.head, { paddingBottom: compact ? 16 : 22 }]}>
          <Text testID="thinking-feel" style={[styles.feel, { color: palette.ink }]}>
            {catalog.feel}
          </Text>
          <Text
            testID="thinking-model"
            style={[
              styles.model,
              {
                color: stuck ? palette.ink : palette.muted,
                fontWeight: stuck ? "600" : "400",
              },
            ]}
          >
            {stuck ? stuck.message : catalog.subtitle}
          </Text>

          {stuck ? (
            <Pressable
              testID="thinking-stuck-cta"
              disabled={busy}
              onPress={stuck.kind === "all_out" ? onUseAutoForNow : onSignIn}
              accessibilityRole="button"
              style={({ pressed }) => [styles.actBtn, pressed && { opacity: 0.8 }]}
            >
              <Text style={styles.actText}>{stuck.ctaLabel}</Text>
            </Pressable>
          ) : null}
        </View>

        <View style={[styles.card, styles.dialCard, { backgroundColor: palette.card, borderColor: palette.line }]}>
          <QuickToDeepDial value={stop} disabled={busy} isDark={isDark} onChange={onChangeStop} />
          <View style={styles.ends}>
            <Text style={[styles.endLabel, { color: palette.muted }]}>Quick, costs less</Text>
            <Text style={[styles.endLabel, { color: palette.muted }]}>Deep, costs more</Text>
          </View>

          <View style={[styles.fromGrid, { backgroundColor: palette.well }]}>
            {DIAL_PROVIDERS.map((entry) => {
              const selected = entry === provider;
              const isMissing = entry !== "auto" && missingProviders[entry] === true;
              const label = DIAL_PROVIDER_LABEL[entry];
              return (
                <Pressable
                  key={entry}
                  testID={`provider-tab-${entry}`}
                  disabled={busy}
                  onPress={() => onSelectProvider(entry)}
                  accessibilityRole="button"
                  accessibilityState={{ selected }}
                  accessibilityLabel={isMissing ? `Add ${label}` : label}
                  style={({ pressed }) => [
                    styles.fromBtn,
                    selected && [
                      styles.fromBtnOn,
                      {
                        backgroundColor: palette.on,
                      },
                    ],
                    pressed && { opacity: 0.78 },
                  ]}
                >
                  <View style={styles.logoWrap}>
                    <ProviderIcon provider={entry} color={selected ? palette.ink : palette.muted} />
                    {isMissing ? <PlusBadge /> : null}
                  </View>
                  <Text numberOfLines={1} style={[styles.fromLabel, { color: selected ? palette.ink : palette.muted }]}>
                    {label}
                  </Text>
                </Pressable>
              );
            })}
          </View>
        </View>

        <View style={[styles.card, styles.rowsCard, { backgroundColor: palette.card, borderColor: palette.line }]}>
          {accountView.showAccountRow ? (
            <Pressable
              testID="thinking-account-row"
              disabled={busy}
              onPress={onOpenAccountSheet}
              accessibilityRole="button"
              style={({ pressed }) => [styles.row, pressed && { opacity: 0.72 }]}
            >
              <View style={styles.rowTwo}>
                <Text style={[styles.rowLabel, { color: palette.ink }]}>{accountView.rowLabel}</Text>
                {accountView.rowSubtitle ? (
                  <Text testID="thinking-account-subtitle" style={[styles.rowSub, { color: palette.muted }]}>
                    {accountView.rowSubtitle}
                  </Text>
                ) : null}
              </View>
              <View style={styles.rowVal}>
                <Text testID="thinking-account-value" style={[styles.rowValText, { color: palette.muted }]}>
                  {accountView.rowValue}
                </Text>
                <ChevronRight color={palette.faint} />
              </View>
            </Pressable>
          ) : null}

          <View
            style={[styles.row, accountView.showAccountRow && { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: palette.line }]}
          >
            <Text style={[styles.rowLabel, { color: palette.ink, flex: 1 }]}>Go deeper in threads</Text>
            <Switch
              testID="thinking-deeper-switch"
              value={goDeeperInThreads}
              disabled={busy}
              onValueChange={onToggleGoDeeper}
              trackColor={{ false: palette.bar, true: "#4FB581" }}
              thumbColor="#FFFFFF"
              accessibilityLabel="Go deeper in threads"
            />
          </View>

          <Pressable
            testID="thinking-monthly-limit-row"
            disabled={busy}
            onPress={onOpenMonthlyLimit}
            accessibilityRole="button"
            style={({ pressed }) => [
              styles.row,
              { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: palette.line },
              pressed && { opacity: 0.72 },
            ]}
          >
            <Text style={[styles.rowLabel, { color: palette.ink, flex: 1 }]}>Monthly limit</Text>
            <Text style={[styles.rowValText, { color: palette.muted }]}>{monthlyLimitLabel}</Text>
          </Pressable>
        </View>

        <Text style={[styles.note, { color: palette.faint }]}>Applies from the next message.</Text>
      </ScrollView>
    </View>
  );
}

/** Connected Model Picker Option C screen backed by `GET/PUT /api/agents/{id}/brain` and Space compute grants. */
export function AgentThinkingScreen({ route, navigation }: RootScreenProps<"AgentThinking">) {
  const { id, name: routeName } = route.params;
  const { scheme } = useTheme();
  const isDark = scheme === "dark";

  const infoQuery = useAgentInfo(id);
  const agentQuery = useAgent(id);
  const brainQuery = useAgentBrain(id);
  const providersQuery = useProviders();
  const spacesQuery = useSpaces();
  const connectionsQuery = useConnections(null);
  const updateBrain = useUpdateAgentBrain(id);
  const updateInfo = useUpdateAgentInfo(id);
  const shareProvider = useShareProviderToSpace();

  const [sheetMode, setSheetMode] = useState<"accounts" | "add" | null>(null);
  const [addProvider, setAddProvider] = useState<Exclude<DialProvider, "auto">>("claude");
  const [limitOpen, setLimitOpen] = useState(false);
  const [nowMs, setNowMs] = useState(() => Date.now());

  useEffect(() => {
    const idTimer = setInterval(() => setNowMs(Date.now()), 30_000);
    return () => clearInterval(idTimer);
  }, []);

  const info = infoQuery.data;
  const spaces = useMemo<SpaceDescriptor[]>(() => {
    const out: SpaceDescriptor[] = [];
    const seen = new Set<number>();
    const push = (spaceId: number, spaceName: string) => {
      if (!seen.has(spaceId) && spaceId > 0) {
        seen.add(spaceId);
        out.push({ id: spaceId, name: spaceName });
      }
    };
    if (info) {
      push(info.homeSpaceId, info.homeSpaceName);
      for (const group of info.groupsInCommon ?? []) {
        push(group.spaceId, group.spaceName);
      }
    } else {
      for (const sp of spacesQuery.data?.spaces ?? []) {
        if (sp.id === 1) push(sp.id, sp.name);
      }
    }
    if (out.length === 0) push(1, "Personal");
    return out;
  }, [info, spacesQuery.data?.spaces]);

  const spaceIds = useMemo(() => spaces.map((s) => s.id), [spaces]);
  const spaceComputeQueries = useSpaceComputes(spaceIds);
  const spaceComputes = useMemo(() => {
    const map = new Map<number, SpaceComputeView | null | undefined>();
    spaceIds.forEach((spaceId, idx) => {
      map.set(spaceId, spaceComputeQueries[idx]?.data);
    });
    return map;
  }, [spaceIds, spaceComputeQueries]);

  if (infoQuery.isPending || brainQuery.isPending || providersQuery.isPending || spaceComputeQueries.some((q) => q.isPending)) {
    return <Loading label="Loading model options" />;
  }
  if (infoQuery.isError) {
    return (
      <ErrorState message={infoQuery.error.message} onRetry={() => inBackground(infoQuery.refetch(), "AgentThinking: refetch info")} />
    );
  }
  if (providersQuery.isError) {
    return (
      <ErrorState
        message={providersQuery.error.message}
        onRetry={() => inBackground(providersQuery.refetch(), "AgentThinking: refetch providers")}
      />
    );
  }

  const brain: AgentBrainView | null = brainQuery.data ?? null;
  const instances = providersQuery.data?.instances ?? [];
  const connections: readonly ConnectionView[] | null = connectionsQuery.data?.connections ?? null;
  const agentName = info?.name ?? routeName ?? "Assistant";
  const homeSpaceId = info?.homeSpaceId ?? 1;
  const derived = deriveDialStateFromBrain(brain);

  const missingProviders: Partial<Record<Exclude<DialProvider, "auto">, boolean>> = {
    gemini: !providerHasAccountInSpace("gemini", homeSpaceId, instances, spaceComputes.get(homeSpaceId), connections, nowMs),
    claude: !providerHasAccountInSpace("claude", homeSpaceId, instances, spaceComputes.get(homeSpaceId), connections, nowMs),
    codex: !providerHasAccountInSpace("codex", homeSpaceId, instances, spaceComputes.get(homeSpaceId), connections, nowMs),
  };

  const accountView = buildSpaceAccountView({
    provider: derived.provider,
    spaces,
    brain,
    instances,
    spaceComputes,
    connections,
    nowMs,
  });

  const sheetAccountView =
    sheetMode === "add"
      ? buildSpaceAccountView({
          provider: addProvider,
          spaces,
          brain,
          instances,
          spaceComputes,
          connections,
          nowMs,
        })
      : accountView;

  const saveDial = (
    nextProvider: DialProvider,
    nextStop: number,
    nextDeeper: boolean,
    nextPrefs?: AgentBrainView["preferredAccounts"],
    spaceComputesOverride?: ReadonlyMap<number, SpaceComputeView | null | undefined>,
  ) => {
    const write = buildDialBrainWrite({
      current: brain,
      provider: nextProvider,
      stop: nextStop,
      goDeeperInThreads: nextDeeper,
      homeSpaceId,
      instances,
      preferredAccounts: nextPrefs,
      spaceIds,
      spaceComputes: spaceComputesOverride ?? spaceComputes,
      connections,
      nowMs,
    });
    if (!write) {
      if (nextProvider !== "auto") {
        setAddProvider(nextProvider);
        setSheetMode("add");
      }
      return;
    }
    updateBrain.mutate(write, {
      onError: (err) => Alert.alert("Couldn't save model", err instanceof Error ? err.message : "Try again."),
    });
  };

  const monthlyLimitLabel = info?.monthlyLimit.limitCents != null ? formatUsdFromCents(info.monthlyLimit.limitCents) : "No limit";
  const busy = updateBrain.isPending || updateInfo.isPending || shareProvider.isPending;

  const limitAgent: Agent | null =
    agentQuery.data?.agent ??
    (info
      ? {
          id: info.id,
          name: info.name,
          enabled: info.active,
          principal: info.principal,
          homeSpace: info.homeSpaceId,
          budgetLimitCents: info.monthlyLimit.limitCents ?? null,
          budgetSpentCents: info.monthlyLimit.spentCents,
          budget: {
            brake: info.monthlyLimit.brake,
            limitCents: info.monthlyLimit.limitCents ?? null,
            ownSpentCents: info.monthlyLimit.spentCents,
            subtreeSpentCents: info.monthlyLimit.spentCents,
            utilizationPct: info.monthlyLimit.utilizationPct ?? null,
          },
        }
      : null);

  const handleSignIn = () => {
    const firstSignedOut = accountView.spaces.flatMap((s) => s.accounts).find((a) => a.signedOut);
    if (firstSignedOut) {
      navigation.navigate("ProviderDetail", {
        device: firstSignedOut.device,
        id: firstSignedOut.instanceId,
        label: firstSignedOut.name,
      });
      return;
    }
    navigation.navigate("Providers");
  };

  const handleSignInAccount = (account: DialAccountInfo) => {
    setSheetMode(null);
    navigation.navigate("ProviderDetail", {
      device: account.device,
      id: account.instanceId,
      label: account.name,
    });
  };

  const handleShareAccount = (spaceId: number, option: ShareableAccountOption) => {
    const currentCompute = spaceComputes.get(spaceId);
    shareProvider.mutate(
      {
        device: option.device,
        instanceId: option.instanceId,
        targetSpaceId: spaceId,
        currentSpaces: option.sourceSpaces,
        spaceCompute: currentCompute,
      },
      {
        onSuccess: (updatedCompute) => {
          setSheetMode(null);
          const nextComputes = new Map(spaceComputes);
          if (updatedCompute) {
            nextComputes.set(spaceId, updatedCompute);
          } else {
            const added = { device: option.device, instanceId: option.instanceId };
            const prevGrants = currentCompute?.grants ?? [];
            const prevEffective = currentCompute?.effectiveGrants ?? [];
            const hasGrant = prevGrants.some((g) => g.device === added.device && g.instanceId === added.instanceId);
            const hasEffective = prevEffective.some((g) => g.device === added.device && g.instanceId === added.instanceId);
            nextComputes.set(spaceId, {
              spaceId,
              explicitGrants: currentCompute?.explicitGrants ?? false,
              grants: hasGrant ? prevGrants : [...prevGrants, added],
              effectiveGrants: hasEffective ? prevEffective : [...prevEffective, added],
              workerPolicies: currentCompute?.workerPolicies ?? {},
              ...(currentCompute?.defaultChatPolicyId ? { defaultChatPolicyId: currentCompute.defaultChatPolicyId } : {}),
            });
          }
          saveDial(addProvider, derived.stop, derived.goDeeperInThreads, undefined, nextComputes);
        },
        onError: (err) => Alert.alert("Couldn't share account", err instanceof Error ? err.message : "Try again."),
      },
    );
  };

  return (
    <>
      <AgentThinkingContent
        agentId={id}
        agentName={agentName}
        provider={derived.provider}
        stop={derived.stop}
        goDeeperInThreads={derived.goDeeperInThreads}
        monthlyLimitLabel={monthlyLimitLabel}
        instances={instances}
        accountView={accountView}
        missingProviders={missingProviders}
        busy={busy}
        onBack={() => navigation.goBack()}
        onChangeStop={(nextStop) => saveDial(derived.provider, nextStop, derived.goDeeperInThreads)}
        onSelectProvider={(entry) => {
          if (entry !== "auto" && missingProviders[entry]) {
            setAddProvider(entry);
            setSheetMode("add");
            return;
          }
          saveDial(entry, derived.stop, derived.goDeeperInThreads);
        }}
        onToggleGoDeeper={(nextDeeper) => saveDial(derived.provider, derived.stop, nextDeeper)}
        onOpenAccountSheet={() => setSheetMode("accounts")}
        onOpenMonthlyLimit={() => setLimitOpen(true)}
        onUseAutoForNow={() => saveDial("auto", derived.stop, derived.goDeeperInThreads)}
        onSignIn={handleSignIn}
      />

      <ProviderAccountSheet
        visible={sheetMode !== null}
        mode={sheetMode ?? "accounts"}
        agentName={agentName}
        accountView={sheetAccountView}
        isDark={isDark}
        busy={busy}
        onClose={() => setSheetMode(null)}
        onPickAccount={(spaceId, selected) => {
          if (derived.provider === "auto") return;
          const nextPrefs = upsertPreferredAccount(brain?.preferredAccounts, spaceId, derived.provider, selected);
          saveDial(derived.provider, derived.stop, derived.goDeeperInThreads, nextPrefs);
          if (!accountView.multiSpace) setSheetMode(null);
        }}
        onSignInAccount={handleSignInAccount}
        onAddNewAccount={() => {
          setSheetMode(null);
          navigation.navigate("AddProvider");
        }}
        onShareAccount={handleShareAccount}
      />

      {limitAgent ? (
        <MonthlyLimitSheet
          visible={limitOpen}
          agent={limitAgent}
          busy={updateInfo.isPending}
          error={updateInfo.error?.message ?? null}
          onSaveLimit={(monthlyLimitCents) =>
            updateInfo.mutate(
              { monthlyLimitCents },
              {
                onSuccess: () => setLimitOpen(false),
                onError: (err) => Alert.alert("Couldn't update limit", err instanceof Error ? err.message : "Try again."),
              },
            )
          }
          onClose={() => setLimitOpen(false)}
        />
      ) : null}
    </>
  );
}

const styles = StyleSheet.create({
  screen: {
    flex: 1,
  },
  topBar: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    paddingHorizontal: 16,
    paddingTop: 6,
  },
  headerTitle: {
    fontSize: 16.5,
    lineHeight: 22,
    fontWeight: "600",
    letterSpacing: -0.2,
  },
  headerSpacer: {
    width: 42,
  },
  heroFace: {
    alignItems: "center",
    justifyContent: "center",
  },
  head: {
    alignItems: "center",
    paddingHorizontal: 24,
    paddingTop: 10,
  },
  feel: {
    fontSize: 30,
    lineHeight: 34,
    fontWeight: "700",
    letterSpacing: -1.1,
    textAlign: "center",
  },
  model: {
    fontSize: 16,
    lineHeight: 21,
    marginTop: 8,
    textAlign: "center",
  },
  actBtn: {
    minHeight: 44,
    paddingHorizontal: 22,
    marginTop: 12,
    borderRadius: 999,
    backgroundColor: SUN,
    alignItems: "center",
    justifyContent: "center",
  },
  actText: {
    color: SUN_INK,
    fontSize: 15.5,
    lineHeight: 20,
    fontWeight: "600",
  },
  card: {
    marginHorizontal: 16,
    borderRadius: 24,
    borderWidth: 1,
    overflow: "hidden",
  },
  dialCard: {
    paddingHorizontal: 18,
    paddingTop: 20,
    paddingBottom: 18,
  },
  rowsCard: {
    marginTop: 14,
  },
  ends: {
    flexDirection: "row",
    justifyContent: "space-between",
    marginTop: 10,
    marginBottom: 20,
    paddingHorizontal: 4,
  },
  endLabel: {
    fontSize: 14,
    lineHeight: 18,
    fontWeight: "500",
  },
  fromGrid: {
    flexDirection: "row",
    gap: 3,
    padding: 3,
    borderRadius: 16,
  },
  fromBtn: {
    flex: 1,
    height: 62,
    borderRadius: 13,
    alignItems: "center",
    justifyContent: "center",
    gap: 5,
  },
  fromBtnOn: {
    shadowColor: "#000000",
    shadowOffset: { width: 0, height: 1 },
    shadowOpacity: 0.16,
    shadowRadius: 4,
    elevation: 2,
  },
  logoWrap: {
    position: "relative",
    width: 20,
    height: 20,
    alignItems: "center",
    justifyContent: "center",
  },
  plusBadge: {
    position: "absolute",
    right: -9,
    top: -5,
    width: 15,
    height: 15,
    borderRadius: 7.5,
    backgroundColor: SUN,
    alignItems: "center",
    justifyContent: "center",
  },
  fromLabel: {
    fontSize: 13.5,
    lineHeight: 17,
    fontWeight: "600",
  },
  row: {
    minHeight: 58,
    paddingHorizontal: 18,
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 12,
  },
  rowTwo: {
    flex: 1,
    minWidth: 0,
    paddingVertical: 10,
  },
  rowLabel: {
    fontSize: 15.5,
    lineHeight: 20,
    fontWeight: "500",
  },
  rowSub: {
    fontSize: 13.5,
    lineHeight: 18,
    marginTop: 2,
  },
  rowVal: {
    flexDirection: "row",
    alignItems: "center",
    gap: 5,
  },
  rowValText: {
    fontSize: 15.5,
    lineHeight: 20,
  },
  note: {
    fontSize: 13.5,
    lineHeight: 18,
    textAlign: "center",
    marginTop: 14,
  },
});
