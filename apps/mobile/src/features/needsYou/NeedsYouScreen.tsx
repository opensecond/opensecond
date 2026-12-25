import { FlashList, type FlashListRef } from "@shopify/flash-list";
import { useNavigation } from "@react-navigation/native";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  Pressable,
  RefreshControl,
  ScrollView,
  StyleSheet,
  View,
  useWindowDimensions,
  type LayoutChangeEvent,
  type NativeScrollEvent,
  type NativeSyntheticEvent,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import type { Approval } from "@/api";
import { approvalGroups, approvalsSummary } from "@/features/approvals/model";
import { ConnectionPill } from "@/features/connection/ConnectionPill";
import { agentDisplayName } from "@/features/tasks/owner";
import { inBackground } from "@/log";
import { openTask, resolveThreadRoom } from "@/navigation/openTask";
import { needsUiStore, prefsStore } from "@/services";
import { selectActionGone } from "@/state/actions";
import { connectionDiagnosis, offlineReason } from "@/state/connection";
import { useActions, useConnection, useNeedsUi, usePrefs } from "@/state/hooks";
import { selectNeedsGrouping, selectSetNeedsGrouping } from "@/state/prefs";
import { useOpenSecondState, useHasServer } from "@/state/queries";
import { useTheme } from "@/theme";
import {
  Button,
  Chip,
  EmptyState,
  ErrorState,
  FoldRow,
  Icon,
  ListRow,
  Loading,
  Section,
  SectionHeading,
  FloatingTopBar,
  GlassCircle,
  Text,
  TitleCapsule,
  WarmGlow,
  floatingTopInset,
  usePullRefresh,
} from "@/ui";
import { MIN_DECK_PAGE_HEIGHT, PAGE_VERTICAL_PADDING, clampDeckIndex, snapPageIndex, triggerSnapHaptic } from "./deckLayout";
import {
  activeProjectPills,
  buildNeedsItems,
  countActiveFilters,
  deckOrderedItems,
  nextProjectAfter,
  parkedProjectsSummary,
  projectBlockedView,
  whenNames,
  type NeedsItem,
  type When,
} from "./model";
import { NeedsCard } from "./NeedsCard";
import { DeckProgressBar, FiltersSheet, NeedsTopBar, ProjectClosureCard, ProjectStacksSheet } from "./ProjectFocusChrome";
import {
  selectDeckIndex,
  selectFocusedInitialTotal,
  selectFocusedProject,
  selectProjectDecisions,
  selectSelectedProject,
  selectSkippedKeys,
  selectViewMode,
  selectWeightFilter,
  type NeedsUiState,
  type ResolvedDecisionEntry,
} from "./store";
import { DeckPageDots, NextCardRow } from "./WaitingParts";

/** Classifies deck cards into task vs approval recycling pools. */
export function getNeedsDeckItemType(item: NeedsItem): NeedsItem["kind"] {
  return item.kind;
}

/** The deck's side margins, and the space under it for the page dots (above the home indicator). */
const DECK_SIDE = 18;
const DOTS_BAND = 32;

/**
 * Waiting, from Home's Waiting pill: what waits on you, a card at a time, under iOS 26's floating chrome.
 * - Floating top bar: back, the "● Waiting · 3" capsule (a tap picks a project), filters and the Deck/List circle
 * - The deck (the default): a vertical snap pager, the asker's face peeking over the front card, the next card peeking
 *   under it as a compact row, page dots at the foot
 * - Keeps all 4 Typed Decision Gates, 3 Risk Tiers, Decision-Weight filters, List mode, and Zeigarnik closure.
 */
export function NeedsYouScreen() {
  const { colors, spacing, warm } = useTheme();
  const state = useOpenSecondState();
  const hasServer = useHasServer();
  const homeName = usePrefs((s) => s.homeDeviceName) ?? "Home";
  const pull = usePullRefresh(state.refetch);
  const gone = useActions(selectActionGone);
  const diagnosis = useConnection(connectionDiagnosis);
  const noInternet = diagnosis === "offline_no_internet";
  const slowConnecting = diagnosis === "slow_connecting";
  const serverAsleep = diagnosis === "server_unreachable";
  const offline = useConnection(offlineReason);
  const grouping = usePrefs(selectNeedsGrouping);
  const setGrouping = usePrefs(selectSetNeedsGrouping);

  const selectedProject = useNeedsUi(selectSelectedProject);
  const focusedProject = useNeedsUi(selectFocusedProject);
  const focusedInitialTotal = useNeedsUi(selectFocusedInitialTotal);
  const weightFilter = useNeedsUi(selectWeightFilter);
  const viewMode = useNeedsUi(selectViewMode);
  const deckIndex = useNeedsUi(selectDeckIndex);
  const skippedKeys = useNeedsUi(selectSkippedKeys);

  const closureKey = focusedProject ?? (selectedProject !== "all" ? selectedProject : null);
  const selectClosureDecisions = useCallback((s: NeedsUiState) => selectProjectDecisions(s, closureKey), [closureKey]);
  const resolvedDecisions = useNeedsUi(selectClosureDecisions);

  const [projectsOpen, setProjectsOpen] = useState(false);
  const [filtersOpen, setFiltersOpen] = useState(false);
  const [laterOpen, setLaterOpen] = useState(false);
  const [measuredHeight, setMeasuredHeight] = useState(0);
  const navigation = useNavigation();

  const insets = useSafeAreaInsets();
  const window = useWindowDimensions();
  const pagerRef = useRef<FlashListRef<NeedsItem> | null>(null);
  const lastSnappedRef = useRef(0);

  const agentName = agentDisplayName(state.data);
  const built = useMemo(() => buildNeedsItems(state.data, gone), [state.data, gone]);
  const allPills = useMemo(() => activeProjectPills(built.active, "all"), [built.active]);
  const view = useMemo(
    () =>
      projectBlockedView(built.active, built.later, {
        selectedProject,
        focusedProject,
        weightFilter,
        skippedKeys,
      }),
    [built.active, built.later, selectedProject, focusedProject, weightFilter, skippedKeys],
  );
  const deckItems = useMemo(() => deckOrderedItems(view, grouping, skippedKeys), [view, grouping, skippedKeys]);
  const parked = useMemo(
    () => (closureKey ? parkedProjectsSummary(built.active, closureKey) : { projectCount: 0, itemCount: 0, projects: [] }),
    [closureKey, built.active],
  );
  const nextProject = useMemo(() => (closureKey ? nextProjectAfter(built.active, closureKey) : null), [closureKey, built.active]);
  const whenSections = useMemo(() => {
    const order: When[] = ["today", "week", "month"];
    return order.map((when) => ({ when, items: view.visibleActive.filter((it) => it.when === when) })).filter((g) => g.items.length > 0);
  }, [view.visibleActive]);

  const top = floatingTopInset(insets.top, warm.circle);
  const dotsBand = insets.bottom + DOTS_BAND;
  const fallbackDeckHeight = Math.max(MIN_DECK_PAGE_HEIGHT, window.height - top - dotsBand);
  const pageHeight = measuredHeight > 0 ? measuredHeight : fallbackDeckHeight;
  const viewport = {
    pageHeight,
    cardHeight: Math.max(0, pageHeight - PAGE_VERTICAL_PADDING * 2),
    listBottomPadding: insets.bottom + spacing.xl,
  };

  const clampedIndex = clampDeckIndex(deckIndex, deckItems.length);

  useEffect(() => {
    lastSnappedRef.current = 0;
    pagerRef.current?.scrollToOffset?.({ offset: 0, animated: false });
  }, [selectedProject, focusedProject, weightFilter, grouping, viewMode]);

  useEffect(() => {
    if (viewMode !== "deck") return;
    if (deckIndex !== clampedIndex) {
      lastSnappedRef.current = clampedIndex;
      needsUiStore.getState().setDeckIndex(clampedIndex);
      pagerRef.current?.scrollToOffset?.({ offset: clampedIndex * viewport.pageHeight, animated: true });
    }
  }, [deckItems.length, clampedIndex, deckIndex, viewport.pageHeight, viewMode]);

  const handleViewportLayout = useCallback((e: LayoutChangeEvent) => {
    const next = Math.floor(e.nativeEvent.layout.height);
    if (next > 0) setMeasuredHeight((prev) => (prev === next ? prev : next));
  }, []);

  const handleSnapEnd = useCallback(
    (e: NativeSyntheticEvent<NativeScrollEvent>) => {
      const next = snapPageIndex(e.nativeEvent.contentOffset.y, viewport.pageHeight, deckItems.length);
      if (next !== lastSnappedRef.current) {
        lastSnappedRef.current = next;
        needsUiStore.getState().setDeckIndex(next);
        triggerSnapHaptic();
      }
    },
    [viewport.pageHeight, deckItems.length],
  );

  if (!state.data) {
    if (slowConnecting) {
      return (
        <WaitingShell top={top} onBack={navigation.goBack}>
          <ConnectionPill onRetry={hasServer ? () => inBackground(state.refetch(), "NeedsYouScreen: refetch") : undefined} />
          <View style={[styles.fill, { paddingBottom: dotsBand }]}>
            <EmptyState
              icon="refresh-outline"
              title="Slow connection"
              message={`Still reaching ${homeName}… Approvals and decisions appear automatically as soon as the connection clears.`}
              action={
                <Button label="Try again" icon="refresh-outline" onPress={() => inBackground(state.refetch(), "NeedsYouScreen: refetch")} />
              }
            />
          </View>
        </WaitingShell>
      );
    }
    if (noInternet || !hasServer || serverAsleep) {
      return (
        <WaitingShell top={top} onBack={navigation.goBack}>
          <ConnectionPill onRetry={hasServer ? () => inBackground(state.refetch(), "NeedsYouScreen: refetch") : undefined} />
          <View style={[styles.fill, { paddingBottom: dotsBand }]}>
            <EmptyState
              icon={noInternet ? "cloud-offline-outline" : "checkmark-circle-outline"}
              title={noInternet ? "No internet connection" : !hasServer ? "Nothing waiting yet" : `${homeName} is asleep`}
              message={
                noInternet
                  ? "Your phone appears to be offline. Approvals and decisions appear automatically once internet returns."
                  : !hasServer
                    ? "Link a computer when you're ready so approvals and tasks needing your decision arrive here."
                    : `Approvals and decisions from ${homeName} appear here once it wakes up.`
              }
            />
          </View>
        </WaitingShell>
      );
    }
    return (
      <WaitingShell top={top} onBack={navigation.goBack}>
        <ConnectionPill onRetry={() => inBackground(state.refetch(), "NeedsYouScreen: refetch")} />
        <View style={[styles.fill, { paddingBottom: dotsBand }]}>
          {state.isError && offline ? (
            <ErrorState message={offline} onRetry={() => inBackground(state.refetch(), "NeedsYouScreen: refetch")} />
          ) : (
            <Loading label="Reaching OpenSecond" />
          )}
        </View>
      </WaitingShell>
    );
  }

  const stateData = state.data;
  const projectNameFor = (key: string): string => {
    if (key === "other") return "Other";
    return stateData.projects?.find((p) => String(p.id) === key)?.name ?? key;
  };

  const ui = needsUiStore.getState();
  const byProject = grouping !== "when";
  const hiddenProjects = stateData.ui?.hideProjects === true;
  const approvals = stateData.approvals ?? [];
  const waitingApprovals = approvalGroups(approvals).yours.length;
  const approvalsForOthers = built.approvalsForOthers;

  const isFocused = focusedProject !== null;
  const focusedCleared = isFocused && !allPills.some((p) => p.key === focusedProject);
  const filteredCleared = !isFocused && selectedProject !== "all" && !allPills.some((p) => p.key === selectedProject);
  const showClosure = focusedCleared || filteredCleared;

  const activeProjectKey = focusedProject ?? (selectedProject !== "all" ? selectedProject : "all");
  const activeProjectName = activeProjectKey === "all" ? "All" : projectNameFor(activeProjectKey);
  const activeProjectEntry = activeProjectKey === "all" ? null : (allPills.find((p) => p.key === activeProjectKey) ?? null);
  const activeCount = activeProjectKey === "all" ? built.active.length : (activeProjectEntry?.count ?? 0);
  const totalBlockingCount = built.active.filter((it) => it.blocking).length;
  const hasBlocking = activeProjectKey === "all" ? totalBlockingCount > 0 : (activeProjectEntry?.hasBlocking ?? false);
  const activeFilterCount = countActiveFilters(weightFilter, grouping);

  const progressFraction = (() => {
    if (showClosure) return 1;
    if (isFocused) {
      const total = Math.max(focusedInitialTotal, activeCount);
      const handled = Math.max(0, total - activeCount);
      return total > 0 ? handled / total : 1;
    }
    return deckItems.length > 0 ? (clampedIndex + 1) / deckItems.length : 0;
  })();

  const handleEnterFocus = (projectKey: string) => {
    const total = allPills.find((p) => p.key === projectKey)?.count ?? 0;
    ui.enterProjectFocus(projectKey, total);
  };

  const handleResolved = (projectKey: string, entry: ResolvedDecisionEntry) => {
    ui.recordResolved(projectKey, entry);
  };

  const handleSkip = (itemKey: string) => {
    triggerSnapHaptic();
    if (clampedIndex >= deckItems.length - 1 && deckItems.length > 1) {
      lastSnappedRef.current = 0;
      ui.setDeckIndex(0);
      pagerRef.current?.scrollToOffset?.({ offset: 0, animated: true });
    }
    ui.skipItem(itemKey);
  };

  const handleOpenLaterItem = (item: NeedsItem) => {
    setFiltersOpen(false);
    if (item.kind === "approval") {
      navigation.navigate("Approval", { id: item.approval.id });
      return;
    }
    const taskId = item.row.task;
    if (taskId == null) return;
    const threadRoom = resolveThreadRoom(stateData, taskId, item.issue?.threadRoom);
    openTask(navigation, prefsStore.getState().setRoom, taskId, threadRoom);
  };

  const renderCard = (
    item: NeedsItem,
    opts: { showProject?: boolean; tierDeadline?: boolean; focusMode?: boolean; layout?: "deck" | "list" } = {},
  ) => (
    <NeedsCard
      key={item.itemKey}
      item={item}
      agentName={agentName}
      stateData={stateData}
      showProject={opts.showProject ?? !(hiddenProjects && !byProject)}
      tierDeadline={opts.tierDeadline}
      focusMode={opts.focusMode}
      layout={opts.layout ?? "list"}
      cardWidth={window.width - (opts.layout === "deck" ? DECK_SIDE : spacing.md) * 2}
      onResolved={handleResolved}
      onSkip={opts.layout === "deck" || opts.focusMode ? () => handleSkip(item.itemKey) : undefined}
    />
  );

  const approvalsRow =
    approvalsForOthers.length > 0 || (built.active.length === 0 && approvals.length > 0) ? (
      <ApprovalsRow
        approvals={approvals}
        onPress={() => {
          setFiltersOpen(false);
          navigation.navigate("Approvals");
        }}
      />
    ) : null;

  const isEmptyAll = built.active.length === 0 && built.later.length === 0 && !showClosure;
  const pageWidthStyle = {
    height: viewport.pageHeight,
    paddingHorizontal: DECK_SIDE,
    paddingVertical: PAGE_VERTICAL_PADDING,
  };
  const deckMode = viewMode === "deck" && !isEmptyAll;

  // A tap on the next card's row brings it to the front, as a swipe up does.
  const goToCard = (index: number) => {
    const next = clampDeckIndex(index, deckItems.length);
    lastSnappedRef.current = next;
    ui.setDeckIndex(next);
    triggerSnapHaptic();
    pagerRef.current?.scrollToOffset?.({ offset: next * viewport.pageHeight, animated: true });
  };

  const topBar = (
    <NeedsTopBar
      onBack={navigation.goBack}
      activeProjectKey={activeProjectKey}
      activeProjectName={activeProjectName}
      activeCount={activeCount}
      hasBlocking={hasBlocking}
      isFocused={isFocused}
      currentIndex={clampedIndex}
      totalCards={showClosure ? 0 : deckItems.length}
      viewMode={viewMode}
      activeFilterCount={activeFilterCount}
      onOpenProjects={() => setProjectsOpen(true)}
      onToggleViewMode={() => {
        triggerSnapHaptic();
        ui.setViewMode(viewMode === "deck" ? "list" : "deck");
      }}
      onOpenFilters={() => setFiltersOpen(true)}
    />
  );

  return (
    <View style={[styles.fill, { backgroundColor: colors.background }]}>
      <WarmGlow />
      <View style={[styles.fill, { paddingTop: top }]}>
        <ConnectionPill onRetry={() => inBackground(state.refetch(), "NeedsYouScreen: refetch")} />
        {isFocused || showClosure ? (
          <View style={[styles.progress, { marginHorizontal: DECK_SIDE }]}>
            <DeckProgressBar fraction={progressFraction} complete={showClosure} />
          </View>
        ) : null}

        <View style={styles.fill} onLayout={handleViewportLayout}>
          {isEmptyAll ? (
            <ScrollView
              contentContainerStyle={[
                styles.emptyScroll,
                { padding: spacing.md, paddingBottom: viewport.listBottomPadding, gap: spacing.md },
              ]}
              refreshControl={<RefreshControl refreshing={pull.refreshing} onRefresh={pull.onRefresh} tintColor={colors.accent} />}
            >
              {approvalsRow}
              {waitingApprovals > 0 ? null : (
                <EmptyState
                  icon="checkmark-circle-outline"
                  title="Nothing needs you"
                  message={`When ${agentName} needs a decision, or something only you can do, it shows here.`}
                />
              )}
            </ScrollView>
          ) : showClosure && closureKey ? (
            viewMode === "deck" ? (
              <View style={pageWidthStyle}>
                <ProjectClosureCard
                  projectName={projectNameFor(closureKey)}
                  agentName={agentName}
                  resolvedDecisions={resolvedDecisions}
                  laterCount={built.later.filter((it) => it.projectKey === closureKey).length}
                  parked={parked}
                  nextProject={nextProject}
                  onContinueNext={handleEnterFocus}
                  onDone={() => ui.exitProjectFocus()}
                  fullHeight={viewport.cardHeight}
                />
              </View>
            ) : (
              <ScrollView
                testID="needs-list-scroll"
                contentContainerStyle={{
                  padding: DECK_SIDE,
                  paddingTop: spacing.sm,
                  paddingBottom: viewport.listBottomPadding,
                  gap: spacing.md,
                }}
                refreshControl={<RefreshControl refreshing={pull.refreshing} onRefresh={pull.onRefresh} tintColor={colors.accent} />}
              >
                <ProjectClosureCard
                  projectName={projectNameFor(closureKey)}
                  agentName={agentName}
                  resolvedDecisions={resolvedDecisions}
                  laterCount={built.later.filter((it) => it.projectKey === closureKey).length}
                  parked={parked}
                  nextProject={nextProject}
                  onContinueNext={handleEnterFocus}
                  onDone={() => ui.exitProjectFocus()}
                />
              </ScrollView>
            )
          ) : viewMode === "deck" ? (
            deckItems.length === 0 ? (
              <View style={pageWidthStyle}>
                <View
                  style={[
                    styles.emptyCard,
                    {
                      borderRadius: warm.cardRadius,
                      borderColor: colors.borderDefault,
                      backgroundColor: colors.surfaceL2,
                      padding: spacing.xl,
                      gap: spacing.md,
                    },
                  ]}
                >
                  <Icon name="checkmark-circle-outline" size={36} color={colors.textTertiary} />
                  <Text variant="headline" align="center">
                    {weightFilter !== "all" ? "No items match this weight filter" : "All active asks handled"}
                  </Text>
                  <Text variant="callout" tone="secondary" align="center">
                    {weightFilter !== "all"
                      ? `Switch back to All to see the remaining asks${isFocused ? ` in ${activeProjectName}` : ""}.`
                      : `${built.later.length} non-urgent ${built.later.length === 1 ? "item waits" : "items wait"} quietly in Later.`}
                  </Text>
                  {weightFilter !== "all" ? (
                    <Button label="Show all weights" variant="secondary" onPress={() => ui.setWeightFilter("all")} />
                  ) : built.later.length > 0 ? (
                    <Button
                      label={`View Later (${built.later.length})`}
                      variant="secondary"
                      onPress={() => {
                        setLaterOpen(true);
                        setFiltersOpen(true);
                      }}
                    />
                  ) : null}
                </View>
              </View>
            ) : (
              <View style={{ height: viewport.pageHeight, overflow: "hidden" }}>
                {/* Disable FlashList v2's default MVCP and drive snaps with scrollToOffset rather than
                    scrollToIndex so resolving/skipping cards never fights vertical pagingEnabled snapping. */}
                <FlashList<NeedsItem>
                  testID="needs-deck-pager"
                  ref={pagerRef}
                  data={deckItems}
                  keyExtractor={(it) => it.itemKey}
                  getItemType={getNeedsDeckItemType}
                  extraData={{
                    pageHeight: viewport.pageHeight,
                    isFocused,
                    byProject,
                    hiddenProjects,
                    agentName,
                    deckLen: deckItems.length,
                  }}
                  pagingEnabled
                  snapToInterval={viewport.pageHeight}
                  snapToAlignment="start"
                  decelerationRate="fast"
                  disableIntervalMomentum
                  showsVerticalScrollIndicator={false}
                  nestedScrollEnabled
                  maintainVisibleContentPosition={{ disabled: true }}
                  onMomentumScrollEnd={handleSnapEnd}
                  onScrollEndDrag={handleSnapEnd}
                  refreshControl={<RefreshControl refreshing={pull.refreshing} onRefresh={pull.onRefresh} tintColor={colors.accent} />}
                  renderItem={({ item, index }) => {
                    const next = deckItems[index + 1];
                    return (
                      <View style={[styles.page, { height: viewport.pageHeight, paddingHorizontal: DECK_SIDE }]}>
                        {renderCard(item, {
                          layout: "deck",
                          showProject: !isFocused && !(hiddenProjects && !byProject),
                          tierDeadline: byProject || isFocused,
                          focusMode: isFocused,
                        })}
                        <View style={styles.pageGap} />
                        {next ? <NextCardRow item={next} agentName={agentName} onPress={() => goToCard(index + 1)} /> : null}
                      </View>
                    );
                  }}
                />
              </View>
            )
          ) : (
            <ScrollView
              testID="needs-list-scroll"
              contentContainerStyle={{
                padding: DECK_SIDE,
                paddingTop: spacing.sm,
                paddingBottom: viewport.listBottomPadding,
                gap: spacing.md,
              }}
              refreshControl={<RefreshControl refreshing={pull.refreshing} onRefresh={pull.onRefresh} tintColor={colors.accent} />}
            >
              {view.visibleActive.length === 0 && weightFilter !== "all" ? (
                <View
                  style={[
                    styles.emptyFilterBox,
                    {
                      borderRadius: warm.cardRadius,
                      borderColor: colors.borderDefault,
                      backgroundColor: colors.surfaceL2,
                      padding: spacing.lg,
                      gap: spacing.sm,
                    },
                  ]}
                >
                  <Text weight="600">No items match this weight filter</Text>
                  <Button label="Show all weights" variant="secondary" onPress={() => ui.setWeightFilter("all")} />
                </View>
              ) : byProject ? (
                <>
                  {view.blockingNow.length > 0 ? (
                    <View testID="blocking-now-section" style={{ gap: spacing.sm }}>
                      <SectionHeading tone="danger">Blocking now · {view.blockingNow.length}</SectionHeading>
                      {view.blockingNow.map((item) => renderCard(item, { showProject: true, tierDeadline: true, focusMode: isFocused }))}
                    </View>
                  ) : null}

                  {view.projectBlocks.map((block) => (
                    <View key={block.key} testID={`project-block-${block.key}`} style={{ gap: spacing.sm }}>
                      <Pressable
                        onPress={() => handleEnterFocus(block.key)}
                        hitSlop={6}
                        accessibilityRole="button"
                        accessibilityLabel={`Focus ${block.name}`}
                        style={[styles.sectionBar, { gap: spacing.sm }]}
                      >
                        <View style={[styles.sectionTitleRow, { gap: spacing.xs }]}>
                          <SectionHeading tone="needsYou">
                            {block.name} · {block.rows.length}
                          </SectionHeading>
                          {block.blockingCount > 0 ? (
                            <Text variant="caption" tone="tertiary">
                              +{block.blockingCount} blocking
                            </Text>
                          ) : null}
                        </View>
                        {!isFocused ? <Icon name="chevron-forward" size={14} color={colors.textTertiary} /> : null}
                      </Pressable>
                      {block.rows.map((item) => renderCard(item, { showProject: false, tierDeadline: true, focusMode: isFocused }))}
                    </View>
                  ))}
                </>
              ) : (
                whenSections.map((group) => (
                  <View key={group.when} style={{ gap: spacing.sm }}>
                    <SectionHeading tone="needsYou">
                      {whenNames[group.when]} · {group.items.length}
                    </SectionHeading>
                    {group.items.map((item) =>
                      renderCard(item, { showProject: !hiddenProjects && !isFocused, tierDeadline: false, focusMode: isFocused }),
                    )}
                  </View>
                ))
              )}

              {!isFocused && view.visibleLater.length > 0 ? (
                <View style={{ gap: spacing.sm }}>
                  <Section
                    footer={
                      hiddenProjects
                        ? "More than a month out: not counted, so it waits quietly."
                        : "More than a month out, or in a paused project: not counted, so it waits quietly."
                    }
                  >
                    <FoldRow title={`Later · ${view.visibleLater.length}`} open={laterOpen} onToggle={() => setLaterOpen(!laterOpen)} />
                  </Section>
                  {laterOpen ? view.visibleLater.map((item) => renderCard(item, { showProject: true })) : null}
                </View>
              ) : null}

              {approvalsRow}
            </ScrollView>
          )}
        </View>
        {deckMode ? (
          <View style={[styles.dotsBand, { height: dotsBand, paddingBottom: Math.max(0, dotsBand - DOTS_BAND) }]}>
            {showClosure ? null : <DeckPageDots currentIndex={clampedIndex} total={deckItems.length} />}
          </View>
        ) : null}
      </View>

      <ProjectStacksSheet
        visible={projectsOpen}
        onClose={() => setProjectsOpen(false)}
        projects={allPills}
        totalActiveCount={built.active.length}
        totalBlockingCount={totalBlockingCount}
        focusedProject={focusedProject}
        selectedProject={selectedProject}
        parked={parked}
        onSelectAll={() => ui.exitProjectFocus()}
        onFocusProject={handleEnterFocus}
      />

      <FiltersSheet
        visible={filtersOpen}
        onClose={() => setFiltersOpen(false)}
        viewMode={viewMode}
        onChangeViewMode={(mode) => ui.setViewMode(mode)}
        weightFilter={weightFilter}
        onChangeWeight={(w) => ui.setWeightFilter(w)}
        grouping={grouping}
        onChangeGrouping={setGrouping}
        onReset={() => {
          ui.setWeightFilter("all");
          setGrouping("project");
        }}
        laterItems={view.visibleLater}
        laterExpanded={laterOpen}
        onToggleLater={() => setLaterOpen((open) => !open)}
        onOpenLaterItem={handleOpenLaterItem}
        approvalsRow={approvalsRow}
      />
      {topBar}
    </View>
  );
}

/** The page around Waiting's loading and empty states: the glow, the content under the floating bar, back and the title. */
function WaitingShell({ top, onBack, children }: { top: number; onBack: () => void; children: ReactNode }) {
  const { colors } = useTheme();
  return (
    <View style={[styles.fill, { backgroundColor: colors.background }]}>
      <WarmGlow />
      <View style={[styles.fill, { paddingTop: top }]}>{children}</View>
      <FloatingTopBar
        testID="needs-top-bar"
        left={<GlassCircle icon="chevron-back" label="Back" onPress={onBack} testID="needs-back" />}
        center={<TitleCapsule title="Waiting" sunDot />}
      />
    </View>
  );
}

/** Pending approvals waiting on others (or full Approvals inspection entry). */
function ApprovalsRow({ approvals, onPress }: { approvals: readonly Approval[]; onPress: () => void }) {
  const summary = approvalsSummary(approvals);
  return (
    <Section title="Approvals" tone={summary.yours > 0 ? "needsYou" : "secondary"}>
      <ListRow
        key="approvals"
        icon="shield-checkmark-outline"
        iconWeight={summary.yours > 0 ? "duotone" : "regular"}
        title={summary.title}
        subtitle={summary.subtitle ?? undefined}
        trailing={summary.yours > 0 ? <Chip label={String(summary.yours)} tone="needsYou" strong /> : undefined}
        onPress={onPress}
      />
    </Section>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  emptyScroll: { flexGrow: 1 },
  emptyCard: { flex: 1, borderWidth: 1, justifyContent: "center", alignItems: "center" },
  progress: { marginBottom: 8 },
  page: { paddingTop: 20 },
  pageGap: { flexGrow: 1, minHeight: 14 },
  dotsBand: { justifyContent: "center" },
  emptyFilterBox: { borderWidth: 1, alignItems: "flex-start" },
  sectionBar: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  sectionTitleRow: { flexDirection: "row", alignItems: "center", flexWrap: "wrap", flex: 1 },
});
