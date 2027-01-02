import {
  EFFORT_LEVELS,
  evaluateDeviceFollowsModel,
  normalizeEffortLevel,
  providerFamilyLabel,
  searchPickerModels,
  visibleProviderFamilies,
  type AddModelsPathId,
  type ProviderFamily,
} from "@opensecond/client-sync/modelPicker";
import * as Haptics from "expo-haptics";
import { useMemo, useState } from "react";
import { Pressable, ScrollView, StyleSheet, View } from "react-native";
import type { ModelKey, ModelOptionSpec, ModelSelection, PickerInstance, PickerModel, PickerPage, ProviderKind } from "@/api";
import { ProviderBadge } from "@/features/providers/ProviderBadge";
import { inBackground } from "@/log";
import { minTap, useTheme } from "@/theme";
import { Icon, PickChip, SectionHeading, Text, TextField, Toggle } from "@/ui";
import { AddModelsSheet } from "./AddModelsSheet";
import { ProviderLogo } from "./ProviderLogo";
import {
  applyModelOrder,
  initialRail,
  instanceOf,
  isCurrent,
  isFavorite,
  isModelHidden,
  keyOf,
  modeLines,
  moveFavorite,
  moveModelInOrder,
  optionValue,
  pickerRows,
  railItems,
  reasoningOption,
  sameKey,
  sameRail,
  selected,
  selectionFor,
  toggleHiddenModel,
  toggledFavorites,
  withMode,
  withOption,
  type MoveDirection,
  type PickerRow,
  type RailItem,
} from "./picker";

interface SearchableModel {
  id: string;
  label: string;
  shortName: string;
  rawModel: PickerModel;
}

interface SearchableInstance {
  id: string;
  driver: string;
  device: string;
  label: string;
  available: boolean;
  models: SearchableModel[];
  rawInstance: PickerInstance;
}

interface PendingDeviceMove {
  row: PickerRow;
  fromDevice: string;
  toDevice: string;
}

function formatDeviceBadge(device: string | null | undefined): string {
  const trimmed = typeof device === "string" ? device.trim() : "";
  if (trimmed.length === 0 || trimmed === "server") return "Cloud";
  return trimmed;
}

function familyProviderKind(family: ProviderFamily): ProviderKind {
  switch (family) {
    case "claude":
      return "anthropic";
    case "openai":
      return "openai";
    case "openrouter":
      return "openrouter";
    case "ollama":
      return "ollama";
    case "gemini":
      return "openai";
    case "other":
      return "openai-compatible";
  }
}

/**
 * The composer's model picker on a phone: a rail of instances (★ Favorites first) paired with
 * progressive-disclosure provider family filter chips, cross-source search across every configured
 * provider and device, a 5-level Effort selector for reasoning models, compact `Auto ⌄` access mode
 * switcher, optional `Start afresh`, `+ Add models` guided setup sheet, and inline confirmation when
 * moving a running thread across devices ("device follows the model").
 */
export function ModelPicker({
  page,
  busy = false,
  currentDevice,
  isRunningThread = false,
  onSelect,
  onFavorites,
  onModelOrder,
  onHiddenModels,
  onAddModelsPath,
  onMoveDevice,
  onStartAfresh,
}: {
  page: PickerPage;
  busy?: boolean;
  /** Execution device currently bound to this thread (`null` / `"server"` for Cloud). */
  currentDevice?: string | null;
  /** When true, selecting a model on a different device asks for confirmation before calling `onSelect`. */
  isRunningThread?: boolean;
  onSelect: (selection: ModelSelection) => void;
  onFavorites: (favorites: PickerPage["favorites"]) => void;
  onModelOrder?: (modelOrder: Record<string, string[]>) => void;
  onHiddenModels?: (hiddenModels: ModelKey[]) => void;
  /** Invoked when the user picks one of the 4 guided paths in `AddModelsSheet`. */
  onAddModelsPath?: (pathId: AddModelsPathId) => void;
  /** Optional handler invoked when confirming `"Device follows the model"` before selecting the new model. */
  onMoveDevice?: (nextDevice: string) => Promise<void> | void;
  /** Optional callback rendering a `Start afresh` action inside the picker. */
  onStartAfresh?: () => void;
}) {
  const { colors, radius, spacing } = useTheme();
  const [rail, setRail] = useState<RailItem>(() => initialRail(page));
  const [familyFilter, setFamilyFilter] = useState<ProviderFamily | "all">("all");
  const [query, setQuery] = useState("");
  const [reordering, setReordering] = useState(false);
  const [modesOpen, setModesOpen] = useState(false);
  const [addModelsOpen, setAddModelsOpen] = useState(false);
  const [pendingMove, setPendingMove] = useState<PendingDeviceMove | null>(null);

  const railInstance = rail.kind === "instance" ? instanceOf(page, rail.id) : undefined;
  const includeHidden = reordering;
  const trimmedQuery = query.trim();
  const isCrossSource = trimmedQuery.length > 0 || familyFilter !== "all";

  const families = useMemo(() => visibleProviderFamilies(page.instances), [page.instances]);

  const searchableInstances = useMemo<SearchableInstance[]>(
    () =>
      page.instances.map((inst) => ({
        id: inst.id,
        driver: inst.driver,
        device: inst.device,
        label: inst.label,
        available: inst.available,
        rawInstance: inst,
        models: applyModelOrder(inst.models, inst.id, page.modelOrder).map((m) => ({
          id: m.id,
          label: m.name,
          shortName: m.shortName,
          rawModel: m,
        })),
      })),
    [page.instances, page.modelOrder],
  );

  const { rows, deviceLabels } = useMemo(() => {
    const labels = new Map<string, string>();
    if (!isCrossSource) {
      const base = pickerRows(page, rail, query, { includeHidden });
      for (const row of base) {
        labels.set(`${row.instance.id}/${row.model.id}`, formatDeviceBadge(row.instance.device));
      }
      return { rows: base, deviceLabels: labels };
    }
    const hits = searchPickerModels<SearchableInstance, SearchableModel>(searchableInstances, query, familyFilter);
    const list: PickerRow[] = [];
    for (const hit of hits) {
      const key: ModelKey = { instanceId: hit.instance.id, model: hit.model.id };
      const hidden = isModelHidden(page.hiddenModels, key);
      if (!includeHidden && hidden) continue;
      const rowKey = `${hit.instance.id}/${hit.model.id}`;
      labels.set(rowKey, hit.deviceLabel);
      list.push({
        instance: hit.instance.rawInstance,
        model: hit.model.rawModel,
        current: isCurrent(page, key),
        favorite: isFavorite(page, key),
        hidden,
      });
    }
    return { rows: list, deviceLabels: labels };
  }, [familyFilter, includeHidden, isCrossSource, page, query, rail, searchableInstances]);

  const current = selected(page);
  const currentModes = useMemo(() => modeLines(current?.instance, page.selection?.mode), [current?.instance, page.selection?.mode]);
  const activeModeLabel = currentModes.find((line) => line.checked)?.label ?? currentModes.find((line) => line.allowed)?.label ?? "Auto";

  const favorites = page.favorites ?? [];
  const canReorderHere =
    !isCrossSource &&
    (rail.kind === "favorites"
      ? favorites.length > 1 || Boolean(onHiddenModels)
      : Boolean(railInstance && (onModelOrder || onHiddenModels)));

  const choose = (row: PickerRow) => {
    if (reordering || row.current || !row.instance.available) return;
    const effectiveCurrentDevice = currentDevice !== undefined ? currentDevice : (current?.instance.device ?? null);
    const outcome = evaluateDeviceFollowsModel(effectiveCurrentDevice, row.instance.device, isRunningThread);
    if (outcome.action === "confirm_move") {
      inBackground(Haptics.selectionAsync(), "ModelPicker: confirmMove");
      setPendingMove({ row, fromDevice: outcome.fromDevice, toDevice: outcome.toDevice });
      return;
    }
    setPendingMove(null);
    inBackground(Haptics.selectionAsync(), "ModelPicker: choose");
    onSelect(selectionFor(page, row.instance, row.model));
  };

  const confirmMove = () => {
    if (!pendingMove) return;
    const { row, toDevice } = pendingMove;
    setPendingMove(null);
    inBackground(Haptics.selectionAsync(), "ModelPicker: moveAndSwitch");
    if (onMoveDevice) {
      inBackground(
        Promise.resolve(onMoveDevice(toDevice))
          .then(() => onSelect(selectionFor(page, row.instance, row.model)))
          .catch(() => undefined),
        "ModelPicker: onMoveDevice",
      );
      return;
    }
    onSelect(selectionFor(page, row.instance, row.model));
  };

  const star = (row: PickerRow) => {
    inBackground(Haptics.selectionAsync(), "ModelPicker: star");
    onFavorites(toggledFavorites(page, keyOf(row)));
  };

  const toggleHide = (row: PickerRow) => {
    if (!onHiddenModels) return;
    inBackground(Haptics.selectionAsync(), "ModelPicker: toggleHide");
    onHiddenModels(toggleHiddenModel(page.hiddenModels, keyOf(row)));
  };

  const moveRow = (row: PickerRow, direction: MoveDirection) => {
    const key = keyOf(row);
    if (rail.kind === "favorites") {
      const idx = favorites.findIndex((f) => sameKey(f, key));
      if (idx < 0) return;
      inBackground(Haptics.selectionAsync(), "ModelPicker: moveFavorite");
      onFavorites(moveFavorite(favorites, idx, direction));
      return;
    }
    if (railInstance && onModelOrder) {
      inBackground(Haptics.selectionAsync(), "ModelPicker: moveModel");
      onModelOrder(moveModelInOrder(railInstance.models, page.modelOrder, railInstance.id, row.model.id, direction));
    }
  };

  const moveBounds = (row: PickerRow, rowIndex: number): { canUp: boolean; canDown: boolean } => {
    if (rail.kind === "favorites") {
      const key = keyOf(row);
      const idx = favorites.findIndex((f) => sameKey(f, key));
      return { canUp: idx > 0, canDown: idx >= 0 && idx < favorites.length - 1 };
    }
    if (!onModelOrder || !railInstance) return { canUp: false, canDown: false };
    return { canUp: rowIndex > 0, canDown: rowIndex < rows.length - 1 };
  };

  return (
    <View style={{ gap: spacing.md }}>
      <Rail
        page={page}
        rail={rail}
        onRail={(next) => {
          setFamilyFilter("all");
          setPendingMove(null);
          setRail(next);
        }}
      />

      {families.length > 0 ? (
        <ScrollView
          horizontal
          showsHorizontalScrollIndicator={false}
          contentContainerStyle={{ paddingHorizontal: spacing.lg, gap: spacing.xs }}
          accessibilityRole="tablist"
          accessibilityLabel="Provider families"
        >
          <PickChip
            label="All"
            selected={familyFilter === "all"}
            onPress={() => setFamilyFilter("all")}
            accessibilityLabel="All providers"
          />
          {families.map((family) => {
            const label = providerFamilyLabel(family);
            const selectedFamily = familyFilter === family;
            return (
              <Pressable
                key={family}
                testID={`mobile-model-picker-family-${family}`}
                onPress={() => {
                  inBackground(Haptics.selectionAsync(), "ModelPicker: family");
                  setFamilyFilter((prev) => (prev === family ? "all" : family));
                }}
                accessibilityRole="tab"
                accessibilityState={{ selected: selectedFamily }}
                accessibilityLabel={`Filter by ${label}`}
                style={({ pressed }) => [
                  styles.familyChip,
                  {
                    backgroundColor: selectedFamily ? colors.accent : colors.surface,
                    borderColor: selectedFamily ? colors.accent : colors.border,
                    borderRadius: radius.pill,
                    opacity: pressed ? 0.72 : 1,
                  },
                ]}
              >
                <ProviderLogo kind={familyProviderKind(family)} color={selectedFamily ? colors.onAccent : colors.textSecondary} size={14} />
                <Text
                  variant="footnote"
                  weight={selectedFamily ? "600" : "500"}
                  style={{ color: selectedFamily ? colors.onAccent : colors.text }}
                  numberOfLines={1}
                >
                  {label}
                </Text>
              </Pressable>
            );
          })}
        </ScrollView>
      ) : null}

      {!isCrossSource && railInstance && !railInstance.available ? (
        <Text variant="footnote" tone="warning" style={{ paddingHorizontal: spacing.lg }}>
          {railInstance.why?.trim() || `${railInstance.label} can't answer now.`}
        </Text>
      ) : null}

      <View style={[styles.searchRow, { paddingHorizontal: spacing.lg, gap: spacing.sm }]}>
        <View style={styles.searchField}>
          <TextField
            value={query}
            onChangeText={setQuery}
            placeholder="Search all models, providers, devices"
            autoCapitalize="none"
            autoCorrect={false}
            clearButtonMode="while-editing"
            returnKeyType="search"
            accessibilityLabel="Search models"
          />
        </View>
        {canReorderHere ? (
          <Pressable
            onPress={() => {
              inBackground(Haptics.selectionAsync(), "ModelPicker: toggleReorder");
              setReordering((prev) => !prev);
            }}
            accessibilityRole="button"
            accessibilityState={{ selected: reordering }}
            accessibilityLabel={reordering ? "Done reordering models" : "Reorder models"}
            style={({ pressed }) => [
              styles.reorderBtn,
              {
                backgroundColor: reordering ? `${colors.accent}18` : colors.surfaceRaised,
                borderColor: reordering ? colors.accent : colors.border,
                borderRadius: radius.sm,
                opacity: pressed ? 0.7 : 1,
              },
            ]}
          >
            <Icon
              name={reordering ? "checkmark" : "swap-horizontal-outline"}
              size={14}
              color={reordering ? colors.accent : colors.textSecondary}
            />
            <Text variant="footnote" weight="600" tone={reordering ? "accent" : "secondary"}>
              {reordering ? "Done" : "Reorder"}
            </Text>
          </Pressable>
        ) : null}
      </View>

      {pendingMove ? (
        <View
          testID="mobile-device-follows-confirm"
          style={[
            styles.confirmBanner,
            {
              marginHorizontal: spacing.lg,
              padding: spacing.md,
              borderRadius: radius.md,
              backgroundColor: colors.surfaceRaised,
              borderColor: colors.warning,
              gap: spacing.sm,
            },
          ]}
        >
          <View style={[styles.line, { gap: spacing.xs }]}>
            <Icon name="warning-outline" size={16} color={colors.warning} />
            <Text variant="footnote" weight="600" style={styles.text}>
              {`Move this session from ${formatDeviceBadge(pendingMove.fromDevice)} to ${formatDeviceBadge(pendingMove.toDevice)}?`}
            </Text>
          </View>
          <View style={[styles.line, { gap: spacing.sm }]}>
            <Pressable
              testID="mobile-device-follows-move"
              onPress={confirmMove}
              disabled={busy}
              accessibilityRole="button"
              accessibilityLabel={`Move and switch to ${pendingMove.row.model.name}`}
              style={({ pressed }) => [
                styles.confirmAction,
                { backgroundColor: colors.accent, borderRadius: radius.sm, opacity: pressed || busy ? 0.75 : 1 },
              ]}
            >
              <Text variant="footnote" weight="600" style={{ color: colors.onAccent }}>
                Move &amp; switch
              </Text>
            </Pressable>
            <Pressable
              testID="mobile-device-follows-cancel"
              onPress={() => setPendingMove(null)}
              accessibilityRole="button"
              accessibilityLabel="Cancel move"
              style={({ pressed }) => [
                styles.confirmAction,
                {
                  backgroundColor: colors.surface,
                  borderColor: colors.border,
                  borderWidth: StyleSheet.hairlineWidth,
                  borderRadius: radius.sm,
                  opacity: pressed ? 0.7 : 1,
                },
              ]}
            >
              <Text variant="footnote" weight="600" tone="secondary">
                Cancel
              </Text>
            </Pressable>
          </View>
        </View>
      ) : null}

      <View>
        {rows.length === 0 ? (
          <Text variant="footnote" tone="secondary" style={{ paddingHorizontal: spacing.lg, paddingVertical: spacing.sm }}>
            {trimmedQuery
              ? "No model matches across your providers."
              : familyFilter !== "all"
                ? `No ${providerFamilyLabel(familyFilter)} models available.`
                : rail.kind === "favorites"
                  ? "No favourites yet: tap a model's star to keep it here."
                  : "This provider lists no models."}
          </Text>
        ) : (
          rows.map((row, i) => {
            const bounds = moveBounds(row, i);
            const rowKey = `${row.instance.id}/${row.model.id}`;
            const showInstance = rail.kind === "favorites" || isCrossSource;
            const deviceLabel = isCrossSource || rail.kind === "favorites" ? deviceLabels.get(rowKey) : undefined;
            return (
              <View key={rowKey}>
                {i > 0 ? <View style={[styles.hairline, { backgroundColor: colors.border, marginLeft: spacing.lg }]} /> : null}
                <ModelLine
                  row={row}
                  showInstance={showInstance}
                  deviceLabel={deviceLabel}
                  reordering={reordering}
                  canMoveUp={bounds.canUp}
                  canMoveDown={bounds.canDown}
                  canToggleHidden={Boolean(onHiddenModels)}
                  busy={busy}
                  onChoose={() => choose(row)}
                  onStar={() => star(row)}
                  onMove={(dir) => moveRow(row, dir)}
                  onToggleHidden={() => toggleHide(row)}
                />
              </View>
            );
          })
        )}
      </View>

      <View style={{ paddingHorizontal: spacing.lg }}>
        <Pressable
          testID="mobile-model-picker-add-models"
          onPress={() => {
            inBackground(Haptics.selectionAsync(), "ModelPicker: openAddModels");
            setAddModelsOpen(true);
          }}
          accessibilityRole="button"
          accessibilityLabel="Add models"
          style={({ pressed }) => [
            styles.addModelsBtn,
            {
              backgroundColor: colors.surfaceRaised,
              borderColor: colors.border,
              borderRadius: radius.md,
              opacity: pressed ? 0.72 : 1,
            },
          ]}
        >
          <Icon name="add-circle-outline" size={18} color={colors.accent} />
          <Text variant="footnote" weight="600" tone="accent" style={styles.text}>
            Add models
          </Text>
          <Icon name="chevron-forward" size={15} color={colors.textTertiary} />
        </Pressable>
      </View>

      {current && !reordering ? (
        <OptionsPane
          options={current.model.options ?? []}
          reasoningSpec={reasoningOption(current.model)}
          selection={page.selection!}
          busy={busy}
          onChange={(id, value) => onSelect(withOption(page.selection!, id, value))}
        />
      ) : null}

      {current && !reordering && (currentModes.length > 0 || onStartAfresh) ? (
        <View style={{ gap: spacing.sm, paddingHorizontal: spacing.lg }}>
          <View style={[styles.line, { gap: spacing.sm, flexWrap: "wrap" }]}>
            {currentModes.length > 0 ? (
              <Pressable
                testID="mobile-model-picker-mode-trigger"
                onPress={() => {
                  inBackground(Haptics.selectionAsync(), "ModelPicker: toggleModes");
                  setModesOpen((prev) => !prev);
                }}
                accessibilityRole="button"
                accessibilityState={{ expanded: modesOpen }}
                accessibilityLabel={`Access mode: ${activeModeLabel}`}
                style={({ pressed }) => [
                  styles.modeTrigger,
                  {
                    backgroundColor: colors.surfaceRaised,
                    borderColor: modesOpen ? colors.accent : colors.border,
                    borderRadius: radius.pill,
                    opacity: pressed ? 0.72 : 1,
                  },
                ]}
              >
                <Icon name="shield-checkmark-outline" size={14} color={colors.textSecondary} />
                <Text variant="footnote" weight="600" numberOfLines={1}>
                  {activeModeLabel}
                </Text>
                <Icon name="chevron-down" size={13} color={colors.textTertiary} />
              </Pressable>
            ) : null}
            {onStartAfresh ? (
              <Pressable
                testID="mobile-model-picker-start-afresh"
                onPress={() => {
                  inBackground(Haptics.selectionAsync(), "ModelPicker: startAfresh");
                  onStartAfresh();
                }}
                disabled={busy}
                accessibilityRole="button"
                accessibilityLabel="Start afresh"
                style={({ pressed }) => [
                  styles.modeTrigger,
                  {
                    backgroundColor: colors.surfaceRaised,
                    borderColor: colors.border,
                    borderRadius: radius.pill,
                    opacity: pressed || busy ? 0.68 : 1,
                  },
                ]}
              >
                <Icon name="refresh-outline" size={14} color={colors.textSecondary} />
                <Text variant="footnote" weight="600" tone="secondary" numberOfLines={1}>
                  Start afresh
                </Text>
              </Pressable>
            ) : null}
          </View>
          {modesOpen && currentModes.length > 0 ? (
            <ModesPane
              lines={currentModes}
              instanceLabel={current.instance.label}
              busy={busy}
              onPick={(mode) => {
                onSelect(withMode(page.selection!, mode));
                setModesOpen(false);
              }}
            />
          ) : null}
        </View>
      ) : null}

      <AddModelsSheet visible={addModelsOpen} onClose={() => setAddModelsOpen(false)} onSelectPath={onAddModelsPath} />
    </View>
  );
}

/** The rail across the top: ★ Favorites, then each instance's badge, the selected one with a bar under it. */
function Rail({ page, rail, onRail }: { page: PickerPage; rail: RailItem; onRail: (rail: RailItem) => void }) {
  const { colors, radius, spacing } = useTheme();
  return (
    <ScrollView
      horizontal
      showsHorizontalScrollIndicator={false}
      contentContainerStyle={{ paddingHorizontal: spacing.lg, gap: spacing.sm }}
      accessibilityRole="tablist"
    >
      {railItems(page).map((item) => {
        const on = sameRail(item, rail);
        const instance = item.kind === "instance" ? instanceOf(page, item.id) : undefined;
        const label = instance ? instance.label : "Favorites";
        const dim = instance !== undefined && !instance.available;
        return (
          <Pressable
            key={item.kind === "instance" ? item.id : "favorites"}
            onPress={() => onRail(item)}
            accessibilityRole="tab"
            accessibilityState={{ selected: on }}
            accessibilityLabel={dim ? `${label}, ${instance?.why?.trim() || "can't answer now"}` : label}
            style={({ pressed }) => [styles.railItem, { gap: 4, opacity: pressed ? 0.7 : 1 }]}
          >
            <View style={{ opacity: dim ? 0.45 : 1 }}>
              {instance ? (
                <ProviderBadge instance={instance} size={36} />
              ) : (
                <View style={[styles.favBadge, { borderRadius: 9, backgroundColor: colors.surfaceRaised, borderColor: colors.border }]}>
                  <Icon name="star" size={18} color={colors.warning} />
                </View>
              )}
            </View>
            <Text
              variant="caption"
              tone={on ? "primary" : "secondary"}
              weight={on ? "600" : undefined}
              numberOfLines={1}
              style={styles.railLabel}
            >
              {label}
            </Text>
            <View style={[styles.railBar, { borderRadius: radius.pill, backgroundColor: on ? colors.accent : "transparent" }]} />
          </Pressable>
        );
      })}
    </ScrollView>
  );
}

/** One model: its name (and instance/device label in cross-source & Favorites views), ✓ when in use, and its star or reorder controls. */
function ModelLine({
  row,
  showInstance,
  deviceLabel,
  reordering,
  canMoveUp,
  canMoveDown,
  canToggleHidden,
  busy,
  onChoose,
  onStar,
  onMove,
  onToggleHidden,
}: {
  row: PickerRow;
  showInstance: boolean;
  deviceLabel?: string;
  reordering: boolean;
  canMoveUp: boolean;
  canMoveDown: boolean;
  canToggleHidden: boolean;
  busy: boolean;
  onChoose: () => void;
  onStar: () => void;
  onMove: (dir: MoveDirection) => void;
  onToggleHidden: () => void;
}) {
  const { colors, radius, spacing } = useTheme();
  const off = !row.instance.available;
  const subParts = [
    showInstance ? row.instance.label : null,
    deviceLabel ?? null,
    row.model.isDefault ? "Default" : null,
    row.hidden ? "Hidden" : null,
  ].filter(Boolean);

  if (reordering) {
    return (
      <View style={[styles.line, { paddingHorizontal: spacing.lg, paddingVertical: spacing.xs, gap: spacing.xs }]}>
        {showInstance ? <ProviderBadge instance={row.instance} size={22} /> : null}
        <View style={[styles.text, { opacity: row.hidden ? 0.55 : 1 }]}>
          <Text tone={row.current ? "accent" : "primary"} weight={row.current ? "600" : undefined} numberOfLines={1}>
            {row.model.name}
          </Text>
          {subParts.length > 0 ? (
            <Text variant="footnote" tone="secondary" numberOfLines={1}>
              {subParts.join(" · ")}
            </Text>
          ) : null}
        </View>
        {canToggleHidden ? (
          <Pressable
            onPress={onToggleHidden}
            disabled={busy}
            accessibilityRole="button"
            accessibilityLabel={row.hidden ? `Show ${row.model.name}` : `Hide ${row.model.name}`}
            style={({ pressed }) => [
              styles.hideBtn,
              {
                borderColor: colors.border,
                backgroundColor: row.hidden ? colors.surfaceRaised : "transparent",
                borderRadius: radius.sm,
                opacity: pressed ? 0.65 : 1,
              },
            ]}
          >
            <Text variant="caption" weight="600" tone={row.hidden ? "accent" : "secondary"}>
              {row.hidden ? "Show" : "Hide"}
            </Text>
          </Pressable>
        ) : null}
        <Pressable
          onPress={() => onMove("up")}
          disabled={busy || !canMoveUp}
          accessibilityRole="button"
          accessibilityLabel={`Move ${row.model.name} up`}
          style={({ pressed }) => [styles.moveBtn, { opacity: !canMoveUp ? 0.3 : pressed ? 0.6 : 1 }]}
        >
          <Icon name="arrow-up" size={18} color={colors.textSecondary} />
        </Pressable>
        <Pressable
          onPress={() => onMove("down")}
          disabled={busy || !canMoveDown}
          accessibilityRole="button"
          accessibilityLabel={`Move ${row.model.name} down`}
          style={({ pressed }) => [styles.moveBtn, { opacity: !canMoveDown ? 0.3 : pressed ? 0.6 : 1 }]}
        >
          <Icon name="arrow-down" size={18} color={colors.textSecondary} />
        </Pressable>
      </View>
    );
  }

  return (
    <View style={styles.line}>
      <Pressable
        onPress={onChoose}
        disabled={busy || off}
        accessibilityRole="radio"
        accessibilityState={{ checked: row.current, disabled: off }}
        accessibilityLabel={`${row.model.name}${showInstance ? `, on ${row.instance.label}` : ""}${deviceLabel ? `, ${deviceLabel}` : ""}${row.model.isDefault ? ", default" : ""}`}
        style={({ pressed }) => [
          styles.row,
          {
            gap: spacing.md,
            paddingLeft: spacing.lg,
            paddingVertical: spacing.sm,
            backgroundColor: pressed ? colors.surfaceRaised : "transparent",
            opacity: off ? 0.5 : 1,
          },
        ]}
      >
        {showInstance ? <ProviderBadge instance={row.instance} size={24} /> : null}
        <View style={styles.text}>
          <Text tone={row.current ? "accent" : "primary"} weight={row.current ? "600" : undefined} numberOfLines={1}>
            {row.model.name}
          </Text>
          {subParts.length > 0 ? (
            <View style={[styles.line, { gap: 4 }]}>
              <Text variant="footnote" tone="secondary" numberOfLines={1} style={styles.subText}>
                {subParts.join(" · ")}
              </Text>
            </View>
          ) : null}
        </View>
        {row.current ? <Icon name="checkmark" size={20} color={colors.accent} accessibilityLabel="In use" /> : null}
      </Pressable>
      <Pressable
        onPress={onStar}
        disabled={busy}
        accessibilityRole="button"
        accessibilityState={{ selected: row.favorite }}
        accessibilityLabel={row.favorite ? `Unstar ${row.model.name}` : `Star ${row.model.name}`}
        hitSlop={4}
        style={({ pressed }) => [styles.star, { paddingRight: spacing.lg, opacity: pressed ? 0.6 : 1 }]}
      >
        <Icon name={row.favorite ? "star" : "star-outline"} size={20} color={row.favorite ? colors.warning : colors.textTertiary} />
      </Pressable>
    </View>
  );
}

/**
 * The options of the model in use: reasoning options render the canonical 5-level Effort selector
 * (`Low | Medium | High | Extra high | Max`) when their choices align with `EFFORT_LEVELS`, while
 * non-reasoning selects and booleans render as chips or toggles.
 */
function OptionsPane({
  options,
  reasoningSpec,
  selection,
  busy,
  onChange,
}: {
  options: ModelOptionSpec[];
  reasoningSpec: ModelOptionSpec | undefined;
  selection: ModelSelection;
  busy: boolean;
  onChange: (id: string, value: string) => void;
}) {
  const { spacing } = useTheme();
  if (options.length === 0) return null;
  return (
    <View style={{ gap: spacing.md, paddingHorizontal: spacing.lg }}>
      {options.map((spec) => {
        const value = optionValue(spec, selection.options);
        if (spec.kind === "boolean") {
          return (
            <View key={spec.id} style={[styles.line, { gap: spacing.sm, minHeight: minTap }]}>
              <Text style={styles.text}>{spec.label}</Text>
              <Toggle
                value={value === "true"}
                onChange={(on) => onChange(spec.id, on ? "true" : "false")}
                label={spec.label}
                disabled={busy}
              />
            </View>
          );
        }

        const isEffortSpec =
          reasoningSpec?.id === spec.id &&
          ((spec.choices ?? []).length === 0 || (spec.choices ?? []).some((c) => normalizeEffortLevel(c.value) !== null));

        if (isEffortSpec) {
          const normalizedValue = normalizeEffortLevel(value);
          const choices = spec.choices ?? [];
          return (
            <View key={spec.id} style={{ gap: spacing.xs }} testID="mobile-model-picker-effort">
              <SectionHeading style={{ paddingHorizontal: 0 }}>{spec.label}</SectionHeading>
              <View
                style={[styles.line, { gap: spacing.xs, flexWrap: "wrap" }]}
                accessibilityRole="radiogroup"
                accessibilityLabel={spec.label}
              >
                {EFFORT_LEVELS.map((level) => {
                  const matchedChoice = choices.find((c) => normalizeEffortLevel(c.value) === level.id);
                  const supported = choices.length === 0 || matchedChoice !== undefined;
                  const targetValue = matchedChoice?.value ?? level.id;
                  const isSelected = normalizedValue === level.id;
                  return (
                    <PickChip
                      key={level.id}
                      label={level.label}
                      selected={isSelected}
                      dim={!supported}
                      check
                      onPress={() => (!supported || isSelected || busy ? undefined : onChange(spec.id, targetValue))}
                      accessibilityLabel={`${spec.label}: ${level.label}`}
                    />
                  );
                })}
              </View>
            </View>
          );
        }

        return (
          <View key={spec.id} style={{ gap: spacing.xs }}>
            <SectionHeading style={{ paddingHorizontal: 0 }}>{spec.label}</SectionHeading>
            <View
              style={[styles.line, { gap: spacing.xs, flexWrap: "wrap" }]}
              accessibilityRole="radiogroup"
              accessibilityLabel={spec.label}
            >
              {(spec.choices ?? []).map((c) => (
                <PickChip
                  key={c.value}
                  label={c.label}
                  selected={c.value === value}
                  check
                  onPress={() => (c.value === value || busy ? undefined : onChange(spec.id, c.value))}
                  accessibilityLabel={`${spec.label}: ${c.label}`}
                />
              ))}
            </View>
          </View>
        );
      })}
    </View>
  );
}

/** The access mode dropdown panel: the instance's modes, the one in force checked, a disallowed one greyed with why. */
function ModesPane({
  lines,
  instanceLabel,
  busy,
  onPick,
}: {
  lines: ReturnType<typeof modeLines>;
  instanceLabel: string;
  busy: boolean;
  onPick: (mode: string) => void;
}) {
  const { colors, radius, spacing } = useTheme();
  if (lines.length === 0) return null;
  return (
    <View style={{ gap: spacing.xs }} testID="mobile-model-picker-modes">
      <View style={{ borderRadius: radius.md, borderWidth: StyleSheet.hairlineWidth, borderColor: colors.border, overflow: "hidden" }}>
        {lines.map((line, i) => (
          <View key={line.mode}>
            {i > 0 ? <View style={[styles.hairline, { backgroundColor: colors.border, marginLeft: spacing.md }]} /> : null}
            <Pressable
              onPress={() => (line.checked || !line.allowed || busy ? undefined : onPick(line.mode))}
              disabled={!line.allowed}
              accessibilityRole="radio"
              accessibilityState={{ checked: line.checked, disabled: !line.allowed }}
              accessibilityLabel={line.reason ? `${line.label}, ${line.reason}` : line.label}
              style={({ pressed }) => [
                styles.row,
                {
                  gap: spacing.sm,
                  paddingHorizontal: spacing.md,
                  paddingVertical: spacing.sm,
                  backgroundColor: pressed ? colors.surfaceRaised : "transparent",
                },
              ]}
            >
              <View style={styles.text}>
                <Text tone={!line.allowed ? "tertiary" : line.checked ? "accent" : "primary"} weight={line.checked ? "600" : undefined}>
                  {line.label}
                </Text>
                {line.reason ? (
                  <Text variant="footnote" tone="tertiary" numberOfLines={2}>
                    {line.reason}
                  </Text>
                ) : null}
              </View>
              {line.checked ? <Icon name="checkmark" size={18} color={colors.accent} /> : null}
            </Pressable>
          </View>
        ))}
      </View>
      <View style={[styles.line, { gap: spacing.xs }]}>
        <Icon name="shield-checkmark-outline" size={14} color={colors.textSecondary} />
        <Text variant="caption" tone="secondary" style={styles.text}>
          {`Proof approvals still apply on ${instanceLabel}, whatever the mode.`}
        </Text>
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  line: { flexDirection: "row", alignItems: "center" },
  searchRow: { flexDirection: "row", alignItems: "center" },
  searchField: { flex: 1 },
  familyChip: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    paddingHorizontal: 11,
    minHeight: 32,
    borderWidth: StyleSheet.hairlineWidth,
  },
  reorderBtn: {
    flexDirection: "row",
    alignItems: "center",
    gap: 4,
    paddingHorizontal: 10,
    minHeight: minTap - 6,
    borderWidth: StyleSheet.hairlineWidth,
  },
  confirmBanner: { borderWidth: 1 },
  confirmAction: { paddingHorizontal: 12, minHeight: 34, alignItems: "center", justifyContent: "center" },
  addModelsBtn: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    paddingHorizontal: 12,
    minHeight: minTap - 4,
    borderWidth: StyleSheet.hairlineWidth,
  },
  modeTrigger: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    paddingHorizontal: 12,
    minHeight: 34,
    borderWidth: StyleSheet.hairlineWidth,
  },
  moveBtn: { minHeight: minTap - 6, minWidth: 34, alignItems: "center", justifyContent: "center" },
  hideBtn: {
    minHeight: minTap - 10,
    paddingHorizontal: 8,
    alignItems: "center",
    justifyContent: "center",
    borderWidth: StyleSheet.hairlineWidth,
  },
  row: { flex: 1, minHeight: minTap + 4, flexDirection: "row", alignItems: "center" },
  text: { flex: 1, gap: 2 },
  subText: { flexShrink: 1 },
  hairline: { height: StyleSheet.hairlineWidth },
  star: { minHeight: minTap, minWidth: minTap, alignItems: "flex-end", justifyContent: "center" },
  railItem: { alignItems: "center", width: 64 },
  railLabel: { maxWidth: 64, textAlign: "center" },
  railBar: { width: 24, height: 3 },
  favBadge: { width: 36, height: 36, alignItems: "center", justifyContent: "center", borderWidth: 1 },
});
