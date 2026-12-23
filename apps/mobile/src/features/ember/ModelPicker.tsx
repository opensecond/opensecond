import * as Haptics from "expo-haptics";
import { useState } from "react";
import { Pressable, ScrollView, StyleSheet, View } from "react-native";
import type { ModelKey, ModelOptionSpec, ModelSelection, PickerPage } from "@/api";
import { ProviderBadge } from "@/features/providers/ProviderBadge";
import { inBackground } from "@/log";
import { minTap, useTheme } from "@/theme";
import { Icon, PickChip, SectionHeading, Text, TextField, Toggle } from "@/ui";
import {
  initialRail,
  instanceOf,
  keyOf,
  modeLines,
  moveFavorite,
  moveModelInOrder,
  optionValue,
  pickerRows,
  railItems,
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

/**
 * The composer's model picker on a phone: the desktop's three columns stacked. A rail of instances across the top
 * (★ Favorites first, each instance's coloured initials, the selected one underlined, one that can't answer dimmed),
 * then search and the rail item's models (✓ on the one in use, a star each, plus Reorder mode for ↑/↓ order and
 * hiding models across devices), then the options of the model in use (Effort, Thinking level) and the instance's
 * access modes.
 */
export function ModelPicker({
  page,
  busy = false,
  onSelect,
  onFavorites,
  onModelOrder,
  onHiddenModels,
}: {
  page: PickerPage;
  busy?: boolean;
  onSelect: (selection: ModelSelection) => void;
  onFavorites: (favorites: PickerPage["favorites"]) => void;
  onModelOrder?: (modelOrder: Record<string, string[]>) => void;
  onHiddenModels?: (hiddenModels: ModelKey[]) => void;
}) {
  const { colors, radius, spacing } = useTheme();
  const [rail, setRail] = useState<RailItem>(() => initialRail(page));
  const [query, setQuery] = useState("");
  const [reordering, setReordering] = useState(false);

  const railInstance = rail.kind === "instance" ? instanceOf(page, rail.id) : undefined;
  const includeHidden = reordering;
  const rows = pickerRows(page, rail, query, { includeHidden });
  const current = selected(page);

  const favorites = page.favorites ?? [];
  const canReorderHere =
    rail.kind === "favorites" ? favorites.length > 1 || Boolean(onHiddenModels) : Boolean(railInstance && (onModelOrder || onHiddenModels));

  const choose = (row: PickerRow) => {
    if (reordering || row.current || !row.instance.available) return;
    inBackground(Haptics.selectionAsync(), "ModelPicker: choose");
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
      <Rail page={page} rail={rail} onRail={setRail} />
      {railInstance && !railInstance.available ? (
        <Text variant="footnote" tone="warning" style={{ paddingHorizontal: spacing.lg }}>
          {railInstance.why?.trim() || `${railInstance.label} can't answer now.`}
        </Text>
      ) : null}
      <View style={[styles.searchRow, { paddingHorizontal: spacing.lg, gap: spacing.sm }]}>
        <View style={styles.searchField}>
          <TextField
            value={query}
            onChangeText={setQuery}
            placeholder={rail.kind === "favorites" ? "Search favourites" : `Search ${railInstance?.label ?? "models"}`}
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
      <View>
        {rows.length === 0 ? (
          <Text variant="footnote" tone="secondary" style={{ paddingHorizontal: spacing.lg, paddingVertical: spacing.sm }}>
            {query
              ? "No model matches."
              : rail.kind === "favorites"
                ? "No favourites yet: tap a model's star to keep it here."
                : "This provider lists no models."}
          </Text>
        ) : (
          rows.map((row, i) => {
            const bounds = moveBounds(row, i);
            return (
              <View key={`${row.instance.id}/${row.model.id}`}>
                {i > 0 ? <View style={[styles.hairline, { backgroundColor: colors.border, marginLeft: spacing.lg }]} /> : null}
                <ModelLine
                  row={row}
                  showInstance={rail.kind === "favorites"}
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
      {current && !reordering ? (
        <OptionsPane
          options={current.model.options ?? []}
          selection={page.selection!}
          busy={busy}
          onChange={(id, value) => onSelect(withOption(page.selection!, id, value))}
        />
      ) : null}
      {current && !reordering ? (
        <ModesPane
          lines={modeLines(current.instance, page.selection?.mode)}
          instanceLabel={current.instance.label}
          busy={busy}
          onPick={(mode) => onSelect(withMode(page.selection!, mode))}
        />
      ) : null}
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

/** One model: its name (and its instance, among the favourites), ✓ when in use, and its star or reorder controls. */
function ModelLine({
  row,
  showInstance,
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
  const subParts = [showInstance ? row.instance.label : null, row.model.isDefault ? "Default" : null, row.hidden ? "Hidden" : null].filter(
    Boolean,
  );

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
        accessibilityLabel={`${row.model.name}${showInstance ? `, on ${row.instance.label}` : ""}${row.model.isDefault ? ", default" : ""}`}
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
            <Text variant="footnote" tone="secondary" numberOfLines={1}>
              {subParts.join(" · ")}
            </Text>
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

/** The options of the model in use, each under its own heading: a select's choices as chips with ✓, a switch for on/off. */
function OptionsPane({
  options,
  selection,
  busy,
  onChange,
}: {
  options: ModelOptionSpec[];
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
        if (spec.kind === "boolean")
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

/** The access mode footer: the instance's modes, the one in force checked, a disallowed one greyed with why. */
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
    <View style={{ gap: spacing.xs, paddingHorizontal: spacing.lg }}>
      <SectionHeading style={{ paddingHorizontal: 0 }}>Access mode</SectionHeading>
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
  reorderBtn: {
    flexDirection: "row",
    alignItems: "center",
    gap: 4,
    paddingHorizontal: 10,
    minHeight: minTap - 6,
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
  hairline: { height: StyleSheet.hairlineWidth },
  star: { minHeight: minTap, minWidth: minTap, alignItems: "flex-end", justifyContent: "center" },
  railItem: { alignItems: "center", width: 64 },
  railLabel: { maxWidth: 64, textAlign: "center" },
  railBar: { width: 24, height: 3 },
  favBadge: { width: 36, height: 36, alignItems: "center", justifyContent: "center", borderWidth: 1 },
});
