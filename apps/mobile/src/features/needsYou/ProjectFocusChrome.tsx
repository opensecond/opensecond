import type { ReactNode } from "react";
import { Pressable, ScrollView, StyleSheet, View } from "react-native";
import type { NeedsGroupingPreference } from "@/state/prefs";
import { useTheme, type Palette } from "@/theme";
import { Button, Chip, FloatingTopBar, FoldRow, GlassCircle, Icon, ListRow, Section, Segmented, Sheet, Text, TitleCapsule } from "@/ui";
import { PROGRESS_BAR_HEIGHT } from "./deckLayout";
import {
  DECISION_WEIGHT_OPTIONS,
  projectPickerGroups,
  projectTimingHint,
  urgencyBarPercent,
  type DecisionWeight,
  type NeedsItem,
  type ParkedProjectsSummary,
  type ProjectPillEntry,
} from "./model";
import type { NeedsViewMode, ResolvedDecisionEntry } from "./store";

const HEX6 = /^#[0-9a-fA-F]{6}$/;

function hexWithAlpha(color: string, alpha: number): string {
  if (!HEX6.test(color)) return color;
  const r = parseInt(color.slice(1, 3), 16);
  const g = parseInt(color.slice(3, 5), 16);
  const b = parseInt(color.slice(5, 7), 16);
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

function blendHex(a: string, b: string, weightA: number): string {
  if (!HEX6.test(a) || !HEX6.test(b)) return a;
  const w = Math.max(0, Math.min(1, weightA));
  const mixChan = (offset: number) => {
    const ca = parseInt(a.slice(offset, offset + 2), 16);
    const cb = parseInt(b.slice(offset, offset + 2), 16);
    return Math.round(ca * w + cb * (1 - w))
      .toString(16)
      .padStart(2, "0");
  };
  return `#${mixChan(1)}${mixChan(3)}${mixChan(5)}`;
}

const VIEW_MODE_OPTIONS: readonly { value: NeedsViewMode; label: string }[] = [
  { value: "deck", label: "Deck" },
  { value: "list", label: "List" },
];

const GROUPING_OPTIONS: readonly { value: NeedsGroupingPreference; label: string }[] = [
  { value: "project", label: "By project" },
  { value: "when", label: "By time" },
];

/** Deterministic swatch color for a project key. */
export function swatchColor(key: string, colors: Palette): string {
  if (key === "other") return colors.textTertiary;
  const ring = [colors.accent, colors.warning, colors.info, colors.done, colors.running];
  let hash = 0;
  for (let i = 0; i < key.length; i++) hash = (hash * 31 + key.charCodeAt(i)) | 0;
  return ring[Math.abs(hash) % ring.length]!;
}

export interface NeedsTopBarProps {
  activeProjectKey: string;
  activeProjectName: string;
  activeCount: number;
  hasBlocking: boolean;
  isFocused: boolean;
  currentIndex: number;
  totalCards: number;
  viewMode: NeedsViewMode;
  activeFilterCount: number;
  onOpenProjects: () => void;
  onToggleViewMode: () => void;
  onOpenFilters: () => void;
  /** The back circle at the left (the Waiting page closes back to Home). */
  onBack?: () => void;
}

/** The title capsule's words: "Waiting · 3" across every project, the project's name and count while one is picked. */
export function waitingTitle(activeProjectKey: string, activeProjectName: string, activeCount: number): string {
  return `${activeProjectKey === "all" ? "Waiting" : activeProjectName} · ${activeCount}`;
}

/**
 * The Waiting page's floating top bar: a back circle at the left, the "● Waiting · 3" glass capsule in the middle (a tap
 * picks a project; a picked one shows its own name and colour), and at the right the filters and the Deck/List circle.
 */
export function NeedsTopBar({
  activeProjectKey,
  activeProjectName,
  activeCount,
  isFocused,
  viewMode,
  activeFilterCount,
  onOpenProjects,
  onToggleViewMode,
  onOpenFilters,
  onBack,
}: NeedsTopBarProps) {
  const { colors, warm } = useTheme();
  const scoped = activeProjectKey !== "all";
  return (
    <FloatingTopBar
      testID="needs-top-bar"
      left={onBack ? <GlassCircle icon="chevron-back" label="Back" onPress={onBack} testID="needs-back" /> : undefined}
      center={
        <TitleCapsule
          testID="project-picker-pill"
          title={waitingTitle(activeProjectKey, activeProjectName, activeCount)}
          sunDot={!scoped}
          leading={scoped ? <View style={[styles.swatch, { backgroundColor: swatchColor(activeProjectKey, colors) }]} /> : undefined}
          picker={scoped || isFocused}
          onPress={onOpenProjects}
          accessibilityLabel={`${activeProjectName}, ${activeCount} active. Switch project`}
        />
      }
      right={
        <View style={styles.topRight}>
          <View>
            <GlassCircle
              testID="filters-trigger"
              icon="options-outline"
              label={activeFilterCount > 0 ? `Filters, ${activeFilterCount} active` : "Filters"}
              onPress={onOpenFilters}
            />
            {activeFilterCount > 0 ? (
              <View
                testID="filters-badge"
                pointerEvents="none"
                style={[styles.badgeDot, { backgroundColor: warm.sun, borderColor: colors.background }]}
              >
                <Text variant="caption" weight="600" style={[styles.badgeText, { color: warm.sunInk }]}>
                  {activeFilterCount}
                </Text>
              </View>
            ) : null}
          </View>
          <GlassCircle
            testID="view-mode-toggle"
            icon={viewMode === "deck" ? "list-outline" : "albums-outline"}
            label={viewMode === "deck" ? "Switch to List view" : "Switch to Deck view"}
            onPress={onToggleViewMode}
          />
        </View>
      }
    />
  );
}

/** A thin sun bar under the top bar while one project is in focus: how much of it you have handled. */
export function DeckProgressBar({ fraction, complete = false }: { fraction: number; complete?: boolean }) {
  const { colors, warm } = useTheme();
  const clamped = Math.max(0, Math.min(1, fraction));
  return (
    <View testID="deck-progress-bar" style={[styles.progressTrack, { backgroundColor: warm.track }]}>
      <View
        style={[
          styles.progressFill,
          {
            width: `${Math.round(clamped * 100)}%`,
            backgroundColor: complete ? colors.done : warm.sun,
          },
        ]}
      />
    </View>
  );
}

function BlockingBadge({ count, testID }: { count: number; testID?: string }) {
  const { scheme, colors, radius } = useTheme();
  const isDark = scheme === "dark";
  const high = count >= 2;
  const bg = hexWithAlpha(colors.danger, isDark ? (high ? 0.14 : 0.085) : high ? 0.1 : 0.06);
  const border = hexWithAlpha(colors.danger, isDark ? (high ? 0.28 : 0.18) : high ? 0.24 : 0.15);
  const textColor = isDark ? blendHex(colors.danger, colors.text, high ? 0.72 : 0.56) : colors.danger;

  return (
    <View
      testID={testID}
      style={[
        styles.blockingBadge,
        {
          borderRadius: radius.pill,
          backgroundColor: bg,
          borderColor: border,
        },
      ]}
    >
      <View style={[styles.blockingDot, { backgroundColor: colors.danger }]} />
      <Text variant="caption" weight="600" numberOfLines={1} style={[styles.blockingBadgeText, styles.tnums, { color: textColor }]}>
        {count} blocking
      </Text>
    </View>
  );
}

function PickerQueueRow({
  entry,
  blockingMode,
  maxBlockingCount,
  isFocused,
  referenceNow,
  onSelect,
}: {
  entry: ProjectPillEntry;
  blockingMode: boolean;
  maxBlockingCount: number;
  isFocused: boolean;
  referenceNow: Date;
  onSelect: (projectKey: string) => void;
}) {
  const { scheme, colors } = useTheme();
  const isDark = scheme === "dark";
  const dot = swatchColor(entry.key, colors);
  const hint = projectTimingHint(entry, referenceNow);
  const pct = blockingMode ? urgencyBarPercent(entry.blockingCount, maxBlockingCount) : 0;

  return (
    <Pressable
      testID={`project-stack-${entry.key}`}
      onPress={() => onSelect(entry.key)}
      accessibilityRole="button"
      accessibilityState={{ selected: isFocused }}
      accessibilityLabel={
        blockingMode
          ? `Focus ${entry.name}, ${entry.blockingCount} blocking, ${entry.count} open, ${hint}`
          : `Focus ${entry.name}, ${entry.count} open, ${hint}`
      }
      style={({ pressed }) => [
        blockingMode ? styles.blockingRow : styles.quietRow,
        {
          backgroundColor: pressed ? colors.surfaceRaised : isFocused ? colors.selectedBg : "transparent",
        },
      ]}
    >
      {isFocused ? (
        <View testID={`project-stack-selected-bar-${entry.key}`} style={[styles.selectedBar, { backgroundColor: colors.selectedBar }]} />
      ) : null}
      <View style={styles.pickerRowLeft}>
        <View style={[styles.swatch, !blockingMode && styles.quietSwatch, { backgroundColor: dot }]} />
        {blockingMode ? (
          <View style={styles.blockingNameStack}>
            <View style={styles.nameLine}>
              <Text variant="callout" weight="600" numberOfLines={1} style={[styles.rowName, { color: colors.text }]}>
                {entry.name}
              </Text>
              <Text variant="caption" weight="500" tone="tertiary" numberOfLines={1} style={[styles.rowHint, styles.tnums]}>
                {hint}
              </Text>
            </View>
            <View
              testID={`project-urgency-bar-${entry.key}`}
              accessibilityElementsHidden
              importantForAccessibility="no-hide-descendants"
              style={[styles.urgencyMicroTrack, { backgroundColor: hexWithAlpha(colors.text, isDark ? 0.08 : 0.1) }]}
            >
              <View style={[styles.urgencyMicroFill, { width: `${pct}%`, backgroundColor: colors.danger }]} />
            </View>
          </View>
        ) : (
          <View style={[styles.nameLine, styles.flex]}>
            <Text variant="callout" weight="500" numberOfLines={1} style={[styles.quietRowName, { color: colors.text }]}>
              {entry.name}
            </Text>
            <Text variant="caption" weight="500" tone="tertiary" numberOfLines={1} style={[styles.rowHint, styles.tnums]}>
              {hint}
            </Text>
          </View>
        )}
      </View>
      <View style={styles.pickerRowRight}>
        {blockingMode ? <BlockingBadge testID={`project-blocking-badge-${entry.key}`} count={entry.blockingCount} /> : null}
        <Text variant="footnote" weight="600" tone="secondary" style={[styles.openCountText, styles.tnums]}>
          {entry.count}
        </Text>
        <View style={styles.trailingSlot}>
          {isFocused ? (
            <Icon name="checkmark" size={13} color={colors.accent} />
          ) : (
            <View style={styles.chevronMuted}>
              <Icon name="chevron-forward" size={12} color={colors.textTertiary} />
            </View>
          )}
        </View>
      </View>
    </Pressable>
  );
}

function PickerQueueSection({
  testID,
  title,
  columnLabel,
  entries,
  blockingMode,
  maxBlockingCount,
  focusedProject,
  selectedProject,
  referenceNow,
  groupRadius,
  hairline,
  dividerColor,
  onSelect,
}: {
  testID: string;
  title: string;
  columnLabel: string;
  entries: readonly ProjectPillEntry[];
  blockingMode: boolean;
  maxBlockingCount: number;
  focusedProject: string | null;
  selectedProject: string;
  referenceNow: Date;
  groupRadius: number;
  hairline: number;
  dividerColor: string;
  onSelect: (projectKey: string) => void;
}) {
  const { colors } = useTheme();
  if (entries.length === 0) return null;

  return (
    <View>
      <View testID={testID} style={styles.sectionHeaderRow}>
        <Text variant="caption" weight="600" tone="tertiary" style={styles.sectionHeaderTitle}>
          {title}
        </Text>
        <Text variant="caption" weight="600" tone="tertiary" style={styles.sectionHeaderCol}>
          {columnLabel}
        </Text>
      </View>
      <View style={[styles.groupedList, { backgroundColor: colors.surface, borderColor: colors.border, borderRadius: groupRadius }]}>
        {entries.map((entry, idx) => (
          <View key={entry.key}>
            {idx > 0 ? <View style={[styles.insetDivider, { height: hairline, backgroundColor: dividerColor }]} /> : null}
            <PickerQueueRow
              entry={entry}
              blockingMode={blockingMode}
              maxBlockingCount={maxBlockingCount}
              isFocused={focusedProject === entry.key || (!focusedProject && selectedProject === entry.key)}
              referenceNow={referenceNow}
              onSelect={onSelect}
            />
          </View>
        ))}
      </View>
    </View>
  );
}

/** Grouped Tactile List project picker sheet for switching between All and Project Focus Mode. */
export function ProjectStacksSheet({
  visible,
  onClose,
  projects,
  totalActiveCount,
  totalBlockingCount,
  focusedProject,
  selectedProject,
  parked,
  onSelectAll,
  onFocusProject,
  now,
}: {
  visible: boolean;
  onClose: () => void;
  projects: readonly ProjectPillEntry[];
  totalActiveCount: number;
  totalBlockingCount: number;
  focusedProject: string | null;
  selectedProject: string;
  parked: ParkedProjectsSummary;
  onSelectAll: () => void;
  onFocusProject: (projectKey: string) => void;
  now?: Date;
}) {
  const { scheme, colors, radius, spacing, borderWidth } = useTheme();
  const isDark = scheme === "dark";
  const hairline = borderWidth ?? StyleSheet.hairlineWidth;
  const dividerColor = hairline >= 1 ? colors.border : hexWithAlpha(colors.text, isDark ? 0.07 : 0.08);
  const referenceNow = now ?? new Date();
  const allActive = focusedProject === null && selectedProject === "all";
  const groups = projectPickerGroups(projects);
  const barRadius = Math.min(radius.lg, radius.md + 1);
  const groupRadius = Math.min(radius.lg, radius.md + 2);

  const handleSelectAll = () => {
    onSelectAll();
    onClose();
  };

  const handleSelectProject = (projectKey: string) => {
    onFocusProject(projectKey);
    onClose();
  };

  return (
    <Sheet
      visible={visible}
      title="Projects"
      onClose={onClose}
      left={!allActive ? { label: "Reset", onPress: handleSelectAll } : undefined}
      right={{ label: "Done", onPress: onClose, strong: true }}
    >
      <ScrollView
        showsVerticalScrollIndicator={false}
        contentContainerStyle={{ paddingHorizontal: spacing.lg, paddingTop: spacing.xs, paddingBottom: spacing.xl }}
      >
        <Pressable
          testID="project-stack-all"
          onPress={handleSelectAll}
          accessibilityRole="button"
          accessibilityState={{ selected: allActive }}
          accessibilityLabel={
            totalBlockingCount > 0
              ? `All projects, ${totalBlockingCount} blocking, ${totalActiveCount} open`
              : `All projects, ${totalActiveCount} open`
          }
          style={({ pressed }) => [
            styles.allBar,
            {
              borderRadius: barRadius,
              borderColor: allActive ? colors.selectedBorder : colors.border,
              backgroundColor: pressed ? colors.surfaceRaised : allActive ? colors.selectedBg : colors.surface,
            },
          ]}
        >
          {allActive ? (
            <View testID="project-stack-all-selected-bar" style={[styles.selectedBar, { backgroundColor: colors.selectedBar }]} />
          ) : null}
          <View style={styles.allBarLeft}>
            <View
              style={[
                styles.allIconBox,
                {
                  backgroundColor: allActive ? colors.accentSoft : hexWithAlpha(colors.text, isDark ? 0.055 : 0.05),
                },
              ]}
            >
              <Icon name="layers-outline" size={14} color={allActive ? colors.accent : colors.textSecondary} />
            </View>
            <Text variant="callout" weight="600" numberOfLines={1} style={styles.allTitle}>
              All projects
            </Text>
            {allActive ? <Icon name="checkmark" size={14} color={colors.accent} /> : null}
          </View>
          <View style={styles.pickerRowRight}>
            {totalBlockingCount > 0 ? <BlockingBadge testID="project-stack-all-blocking" count={totalBlockingCount} /> : null}
            <Text variant="footnote" weight="600" tone="secondary" style={[styles.openCountText, styles.tnums]}>
              {totalActiveCount}
            </Text>
            <View style={styles.trailingSlot} />
          </View>
        </Pressable>

        <PickerQueueSection
          testID="projects-section-blocking"
          title="BLOCKING NOW"
          columnLabel="OPEN"
          entries={groups.blocking}
          blockingMode
          maxBlockingCount={groups.maxBlockingCount}
          focusedProject={focusedProject}
          selectedProject={selectedProject}
          referenceNow={referenceNow}
          groupRadius={groupRadius}
          hairline={hairline}
          dividerColor={dividerColor}
          onSelect={handleSelectProject}
        />

        <PickerQueueSection
          testID="projects-section-quiet"
          title="QUIET QUEUES"
          columnLabel="0 BLOCKING"
          entries={groups.quiet}
          blockingMode={false}
          maxBlockingCount={0}
          focusedProject={focusedProject}
          selectedProject={selectedProject}
          referenceNow={referenceNow}
          groupRadius={groupRadius}
          hairline={hairline}
          dividerColor={dividerColor}
          onSelect={handleSelectProject}
        />

        {projects.length > 0 || !allActive ? (
          <View testID="projects-picker-footer" style={styles.pickerFooter}>
            {allActive ? (
              <Text variant="caption" tone="tertiary" style={styles.tnums}>
                Ordered by blocking pressure · {projects.length === 1 ? "1 active" : `all ${projects.length} active`}
              </Text>
            ) : (
              <>
                <Text variant="caption" tone="tertiary" style={styles.tnums}>
                  {parked.projectCount > 0
                    ? `${parked.projectCount} other ${parked.projectCount === 1 ? "queue" : "queues"} parked · ${parked.itemCount} open`
                    : "All other queues clear"}
                </Text>
                <Pressable
                  testID="project-stack-show-all"
                  onPress={handleSelectAll}
                  hitSlop={8}
                  accessibilityRole="button"
                  accessibilityLabel="Show all projects"
                  style={({ pressed }) => ({ opacity: pressed ? 0.7 : 1 })}
                >
                  <Text variant="caption" weight="600" tone="accent">
                    Show all
                  </Text>
                </Pressable>
              </>
            )}
          </View>
        ) : null}
      </ScrollView>
    </Sheet>
  );
}

/** 4-way Decision Weight segmented filter: All · Quick · Choices · Only you. */
export function WeightFilterBar({ value, onChange }: { value: DecisionWeight; onChange: (next: DecisionWeight) => void }) {
  return <Segmented options={DECISION_WEIGHT_OPTIONS} value={value} onChange={onChange} accessibilityLabel="Filter by decision weight" />;
}

/** Bottom sheet housing View mode (Deck/List), Decision Weight, Ordering (By project / By time), and Later items. */
export function FiltersSheet({
  visible,
  onClose,
  viewMode,
  onChangeViewMode,
  weightFilter,
  onChangeWeight,
  grouping,
  onChangeGrouping,
  onReset,
  laterItems,
  laterExpanded,
  onToggleLater,
  onOpenLaterItem,
  approvalsRow,
}: {
  visible: boolean;
  onClose: () => void;
  viewMode: NeedsViewMode;
  onChangeViewMode: (mode: NeedsViewMode) => void;
  weightFilter: DecisionWeight;
  onChangeWeight: (next: DecisionWeight) => void;
  grouping: NeedsGroupingPreference;
  onChangeGrouping: (next: NeedsGroupingPreference) => void;
  onReset: () => void;
  laterItems: readonly NeedsItem[];
  laterExpanded: boolean;
  onToggleLater: () => void;
  onOpenLaterItem: (item: NeedsItem) => void;
  approvalsRow?: ReactNode;
}) {
  const { spacing } = useTheme();
  const hasActiveFilters = weightFilter !== "all" || grouping === "when";

  return (
    <Sheet
      visible={visible}
      title="Filters"
      onClose={onClose}
      left={hasActiveFilters ? { label: "Reset", onPress: onReset } : undefined}
      right={{ label: "Done", onPress: onClose, strong: true }}
    >
      <ScrollView
        showsVerticalScrollIndicator={false}
        contentContainerStyle={{ padding: spacing.lg, gap: spacing.lg, paddingBottom: spacing.xl }}
      >
        <View style={{ gap: spacing.xs }}>
          <Text variant="footnote" weight="600" tone="secondary">
            View
          </Text>
          <Segmented options={VIEW_MODE_OPTIONS} value={viewMode} onChange={onChangeViewMode} accessibilityLabel="View mode" />
        </View>

        <View style={{ gap: spacing.xs }}>
          <Text variant="footnote" weight="600" tone="secondary">
            Decision weight
          </Text>
          <WeightFilterBar value={weightFilter} onChange={onChangeWeight} />
        </View>

        <View style={{ gap: spacing.xs }}>
          <Text variant="footnote" weight="600" tone="secondary">
            Ordering
          </Text>
          <Segmented options={GROUPING_OPTIONS} value={grouping} onChange={onChangeGrouping} accessibilityLabel="Order Needs you" />
        </View>

        {laterItems.length > 0 ? (
          <Section footer="More than a month out, or in a paused project: not counted, so it waits quietly.">
            <FoldRow key="later-fold" title={`Later · ${laterItems.length}`} open={laterExpanded} onToggle={onToggleLater} />
            {laterExpanded
              ? laterItems.map((item) => (
                  <ListRow
                    key={item.itemKey}
                    title={item.headline}
                    subtitle={[item.keyLabel, item.projectName, item.decideBy].filter(Boolean).join(" · ")}
                    onPress={() => onOpenLaterItem(item)}
                  />
                ))
              : null}
          </Section>
        ) : null}

        {approvalsRow}
      </ScrollView>
    </Sheet>
  );
}

/**
 * Zeigarnik closure screen displayed once a focused or filtered project reaches 0 active asks, giving closure
 * and offering one-tap progression to the next open project or Done for now.
 */
export function ProjectClosureCard({
  projectName,
  agentName,
  resolvedDecisions,
  laterCount,
  parked,
  nextProject,
  onContinueNext,
  onDone,
  fullHeight,
}: {
  projectName: string;
  agentName: string;
  resolvedDecisions: readonly ResolvedDecisionEntry[];
  laterCount: number;
  parked: ParkedProjectsSummary;
  nextProject: ProjectPillEntry | null;
  onContinueNext: (projectKey: string) => void;
  onDone: () => void;
  fullHeight?: number;
}) {
  const { colors, radius, spacing } = useTheme();
  const count = resolvedDecisions.length;
  const summaryBody =
    count > 0
      ? `All ${count} ${count === 1 ? "decision" : "decisions"} handled cleanly. Nothing remains blocking ${agentName} in ${projectName}.`
      : `Nothing active needs your decision in ${projectName}.`;
  const laterNote = laterCount > 0 ? ` (${laterCount} non-urgent ${laterCount === 1 ? "item remains" : "items remain"} in Later.)` : "";
  const isFull = fullHeight !== undefined && fullHeight > 0;

  const summaryContent = (
    <>
      <View style={[styles.closureEmblem, { backgroundColor: `${colors.done}20`, borderColor: `${colors.done}44` }]}>
        <Icon name="checkmark-circle" size={30} color={colors.done} />
      </View>

      <Chip label={`${projectName} · Clear`} tone="done" strong />

      <View style={{ gap: spacing.xs, alignItems: "center" }}>
        <Text variant="title" style={styles.centerText}>
          {projectName} is clear
        </Text>
        <Text variant="callout" tone="secondary" style={styles.centerText}>
          {summaryBody}
          {laterNote}
        </Text>
      </View>

      {count > 0 ? (
        <View
          testID="closure-decisions-list"
          style={[
            styles.decisionsBox,
            {
              borderRadius: radius.md,
              borderColor: colors.border,
              backgroundColor: colors.background,
              padding: spacing.md,
              gap: spacing.sm,
            },
          ]}
        >
          {resolvedDecisions.map((entry) => (
            <View key={entry.itemKey} style={[styles.rowBetween, { gap: spacing.sm }]}>
              <View style={[styles.rowLeft, { gap: spacing.xs }]}>
                <Icon name="checkmark-circle" size={14} color={colors.done} />
                <Text variant="caption" tone="tertiary" style={styles.tnums}>
                  {entry.keyLabel}
                </Text>
                <Text variant="footnote" weight="500" numberOfLines={1} style={styles.flex}>
                  {entry.headline}
                </Text>
              </View>
              <Text variant="caption" tone="done" weight="600" numberOfLines={1}>
                {entry.outcome}
              </Text>
            </View>
          ))}
        </View>
      ) : null}

      <Text variant="caption" tone="tertiary" style={[styles.centerText, styles.tnums]}>
        {[
          `${count} ${count === 1 ? "decision" : "decisions"} resolved`,
          "0 blocking",
          parked.projectCount > 0
            ? `${parked.projectCount} other ${parked.projectCount === 1 ? "project" : "projects"} parked (${parked.itemCount})`
            : null,
        ]
          .filter(Boolean)
          .join(" · ")}
      </Text>
    </>
  );

  return (
    <View
      testID="project-closure-screen"
      style={[
        styles.closureCard,
        {
          backgroundColor: colors.surface,
          borderRadius: radius.lg,
          borderColor: `${colors.done}55`,
          padding: spacing.xl,
          gap: spacing.md,
        },
        isFull ? { height: fullHeight, justifyContent: "space-between" } : null,
      ]}
    >
      {isFull ? (
        <ScrollView
          style={styles.closureScroll}
          contentContainerStyle={[styles.closureScrollContent, { gap: spacing.md }]}
          showsVerticalScrollIndicator={false}
        >
          {summaryContent}
        </ScrollView>
      ) : (
        summaryContent
      )}

      <View style={styles.closureActions}>
        {nextProject ? (
          <Button
            label={`Continue to next project: ${nextProject.name} (${nextProject.count})`}
            icon="arrow-forward"
            onPress={() => onContinueNext(nextProject.key)}
            block
          />
        ) : null}
        <Button label="Done for now" variant="secondary" onPress={onDone} block />
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  // The 2.5pt focal bar on a picked row's left edge, the same mark as the desktop's selected rows.
  selectedBar: { position: "absolute", left: 0, top: 8, bottom: 8, width: 2.5, borderRadius: 2 },
  topRight: { flexDirection: "row", alignItems: "center", gap: 8 },
  badgeDot: {
    position: "absolute",
    top: -3,
    right: -3,
    minWidth: 18,
    height: 18,
    borderRadius: 9,
    borderWidth: 1.5,
    paddingHorizontal: 4,
    alignItems: "center",
    justifyContent: "center",
  },
  badgeText: { fontSize: 10, lineHeight: 12 },
  progressTrack: { height: PROGRESS_BAR_HEIGHT, borderRadius: 2, overflow: "hidden" },
  progressFill: { height: "100%", borderRadius: 2 },
  swatch: { width: 8, height: 8, borderRadius: 4, flexShrink: 0 },
  quietSwatch: { opacity: 0.9 },
  tnums: { fontVariant: ["tabular-nums"] },
  allBar: {
    minHeight: 48,
    paddingLeft: 14,
    paddingRight: 12,
    paddingVertical: 10,
    borderWidth: 1,
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 10,
  },
  allBarLeft: { flexDirection: "row", alignItems: "center", gap: 9, flex: 1, minWidth: 0 },
  allIconBox: { width: 24, height: 24, borderRadius: 7, alignItems: "center", justifyContent: "center", flexShrink: 0 },
  allTitle: { fontSize: 14.5, lineHeight: 19, letterSpacing: -0.1, flexShrink: 1 },
  sectionHeaderRow: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    paddingTop: 14,
    paddingBottom: 6,
    paddingLeft: 4,
    paddingRight: 33,
  },
  sectionHeaderTitle: { fontSize: 11, lineHeight: 14, letterSpacing: 0.7 },
  sectionHeaderCol: { fontSize: 11, lineHeight: 14, letterSpacing: 0.65 },
  groupedList: { borderWidth: 1, overflow: "hidden" },
  insetDivider: { marginLeft: 32 },
  blockingRow: {
    minHeight: 52,
    paddingLeft: 14,
    paddingRight: 12,
    paddingVertical: 8,
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 10,
  },
  quietRow: {
    minHeight: 43,
    paddingLeft: 14,
    paddingRight: 12,
    paddingVertical: 8,
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 10,
  },
  pickerRowLeft: { flexDirection: "row", alignItems: "center", gap: 10, flex: 1, minWidth: 0 },
  blockingNameStack: { flex: 1, minWidth: 0, gap: 4 },
  nameLine: { flexDirection: "row", alignItems: "baseline", gap: 7, minWidth: 0 },
  rowName: { fontSize: 14.5, lineHeight: 19, letterSpacing: -0.15, flexShrink: 1 },
  quietRowName: { fontSize: 14, lineHeight: 18, letterSpacing: -0.1, flexShrink: 1 },
  rowHint: { fontSize: 11.5, lineHeight: 15, flexShrink: 0 },
  urgencyMicroTrack: { width: 68, height: 2, borderRadius: 999, overflow: "hidden" },
  urgencyMicroFill: { height: "100%", borderRadius: 999, opacity: 0.85 },
  pickerRowRight: { flexDirection: "row", alignItems: "center", gap: 9, flexShrink: 0 },
  blockingBadge: {
    minHeight: 22,
    paddingHorizontal: 8,
    paddingVertical: 2,
    borderWidth: 1,
    flexDirection: "row",
    alignItems: "center",
    gap: 5,
  },
  blockingDot: { width: 5, height: 5, borderRadius: 3 },
  blockingBadgeText: { fontSize: 11.5, lineHeight: 15, letterSpacing: -0.05 },
  openCountText: { fontSize: 13, lineHeight: 18, minWidth: 24, textAlign: "right" },
  trailingSlot: { width: 12, alignItems: "center", justifyContent: "center" },
  chevronMuted: { opacity: 0.65 },
  pickerFooter: {
    paddingTop: 12,
    paddingHorizontal: 4,
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 8,
  },
  rowBetween: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  rowLeft: { flexDirection: "row", alignItems: "center", flex: 1 },
  flex: { flex: 1 },
  closureCard: { borderWidth: 1, alignItems: "center" },
  closureScroll: { width: "100%", flex: 1 },
  closureScrollContent: { alignItems: "center", paddingBottom: 4 },
  closureEmblem: {
    width: 56,
    height: 56,
    borderRadius: 28,
    borderWidth: 1,
    alignItems: "center",
    justifyContent: "center",
  },
  centerText: { textAlign: "center" },
  decisionsBox: { width: "100%", borderWidth: 1 },
  closureActions: { width: "100%", gap: 8 },
});
