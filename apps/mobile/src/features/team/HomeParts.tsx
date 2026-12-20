import { Pressable, ScrollView, StyleSheet, TextInput, View } from "react-native";
import type { SpaceView } from "@/api";
import { shortAgo } from "@/features/chat/rooms";
import { minTap, useTheme } from "@/theme";
import { GlassPill, Icon, TeammateAvatar, Text } from "@/ui";
import { DOCK_ITEMS, waitingPill, type HomeRow } from "./model";

/**
 * The Waiting pill at the top of the home list: the sun, a count, and a tap to the deck where each waiting thing is a
 * card to swipe or hold to approve. Nothing is drawn at all while nothing waits.
 */
export function WaitingPill({ count, onPress }: { count: number; onPress: () => void }) {
  const { warm, spacing } = useTheme();
  const pill = waitingPill(count);
  if (!pill) return null;
  return (
    <Pressable
      testID="home-waiting-pill"
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={pill.accessibilityLabel}
      style={({ pressed }) => [
        styles.waiting,
        {
          backgroundColor: pressed ? warm.sunPressed : warm.sun,
          borderRadius: warm.pillRadius,
          paddingHorizontal: spacing.lg,
          gap: spacing.sm,
        },
      ]}
    >
      <View style={[styles.waitingDot, { backgroundColor: warm.sunInk }]} />
      <Text variant="headline" style={{ color: warm.sunInk }}>
        {pill.label}
      </Text>
      <Icon name="chevron-forward" size={16} color={warm.sunInk} />
    </Pressable>
  );
}

/**
 * A row of the home list: a teammate's face (or a channel's), its name and when it last spoke, then its last line; a row
 * that waits on you swaps the last line for what it waits on, after a warm sun dot.
 */
export function HomeRowView({ row, onPress }: { row: HomeRow; onPress: () => void }) {
  const { colors, spacing, warm, borderWidth } = useTheme();
  const ago = shortAgo(row.lastAt);
  const waiting = row.waiting > 0;
  return (
    <Pressable
      testID={`home-row-${row.room}`}
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={[row.name, waiting ? `waiting on you: ${row.waitingPreview ?? `${row.waiting}`}` : row.preview]
        .filter(Boolean)
        .join(", ")}
      style={({ pressed }) => [
        styles.row,
        {
          paddingHorizontal: spacing.lg,
          paddingVertical: spacing.md,
          gap: spacing.md,
          backgroundColor: pressed ? colors.surfaceL3 : "transparent",
          borderBottomWidth: borderWidth,
          borderBottomColor: colors.borderLight,
        },
      ]}
    >
      <TeammateAvatar role={row.role} name={row.name} state={row.state} size={44} />
      <View style={styles.rowText}>
        <View style={styles.rowTop}>
          <Text variant="headline" numberOfLines={1} style={styles.flex}>
            {row.kind === "channel" ? `# ${row.name}` : row.name}
          </Text>
          {ago ? (
            <Text variant="caption" tone="tertiary">
              {ago}
            </Text>
          ) : null}
        </View>
        {waiting ? (
          <View style={[styles.rowTop, { gap: spacing.xs + 2 }]}>
            <View testID={`home-row-dot-${row.room}`} style={[styles.dot, { backgroundColor: warm.sun }]} />
            <Text variant="footnote" weight="500" numberOfLines={1} style={styles.flex}>
              {row.waitingPreview ?? (row.waiting === 1 ? "Waiting on you" : `${row.waiting} waiting on you`)}
            </Text>
          </View>
        ) : row.preview ? (
          <Text variant="footnote" tone="secondary" numberOfLines={1}>
            {row.preview}
          </Text>
        ) : null}
      </View>
    </Pressable>
  );
}

/**
 * The Spaces switcher: All, then each Space as a chip with its colour; the one picked is ink-filled. Hidden while there
 * is only the Personal Space (or a server without Spaces).
 */
export function SpacesSwitcher({
  spaces,
  value,
  onChange,
}: {
  spaces: readonly SpaceView[] | null | undefined;
  value: number | null;
  onChange: (space: number | null) => void;
}) {
  const { colors, spacing, radius, borderWidth } = useTheme();
  if (!spaces || spaces.length < 2) return null;
  const chips: { id: number | null; name: string; accent?: string | null }[] = [
    { id: null, name: "All" },
    ...spaces.map((s) => ({ id: s.id, name: s.name, accent: s.accent })),
  ];
  return (
    <ScrollView
      horizontal
      testID="home-spaces"
      showsHorizontalScrollIndicator={false}
      accessibilityRole="tablist"
      contentContainerStyle={{ paddingHorizontal: spacing.lg, gap: spacing.sm }}
    >
      {chips.map((chip) => {
        const picked = chip.id === value;
        return (
          <Pressable
            key={chip.id ?? "all"}
            onPress={() => onChange(chip.id)}
            accessibilityRole="tab"
            accessibilityState={{ selected: picked }}
            accessibilityLabel={chip.id === null ? "Every Space" : chip.name}
            style={[
              styles.chip,
              {
                borderRadius: radius.pill,
                paddingHorizontal: spacing.md,
                gap: spacing.xs + 2,
                backgroundColor: picked ? colors.brand : colors.surface,
                borderWidth,
                borderColor: picked ? colors.brand : colors.borderDefault,
              },
            ]}
          >
            {chip.accent ? <View style={[styles.dot, { backgroundColor: chip.accent }]} /> : null}
            <Text variant="footnote" weight="600" style={{ color: picked ? colors.onBrand : colors.text }}>
              {chip.name}
            </Text>
          </Pressable>
        );
      })}
    </ScrollView>
  );
}

/**
 * The floating dock: Apps, and Search as a glass field you type into; the list below filters as you type. Its own
 * glass floats over the list's end, so nothing else holds the bottom of the screen.
 */
export function HomeDock({
  query,
  onQuery,
  onApps,
  bottom,
}: {
  query: string;
  onQuery: (text: string) => void;
  onApps: () => void;
  /** The safe area under it. */
  bottom: number;
}) {
  const { colors, spacing, warm, type } = useTheme();
  const [apps, search] = DOCK_ITEMS;
  return (
    <View
      testID="home-dock"
      pointerEvents="box-none"
      style={[styles.dock, { bottom: bottom + spacing.sm, gap: spacing.sm, paddingHorizontal: spacing.lg }]}
    >
      <GlassPill interactive style={{ width: warm.dockHeight, height: warm.dockHeight }}>
        <Pressable
          testID="home-dock-apps"
          onPress={onApps}
          accessibilityRole="button"
          accessibilityLabel={apps.label}
          style={styles.dockButton}
        >
          <Icon name={apps.icon} size={22} color={colors.text} />
        </Pressable>
      </GlassPill>
      <GlassPill style={[styles.flex, { height: warm.dockHeight }]}>
        <View style={[styles.searchRow, { paddingHorizontal: spacing.lg, gap: spacing.sm }]}>
          <Icon name={search.icon} size={18} color={colors.textSecondary} />
          <TextInput
            testID="home-dock-search"
            value={query}
            onChangeText={onQuery}
            placeholder={search.label}
            placeholderTextColor={colors.textTertiary}
            accessibilityLabel="Search teammates and channels"
            returnKeyType="search"
            autoCorrect={false}
            clearButtonMode="while-editing"
            style={[styles.flex, { color: colors.text, fontSize: type.body.fontSize, minHeight: minTap }]}
          />
        </View>
      </GlassPill>
    </View>
  );
}

const styles = StyleSheet.create({
  flex: { flex: 1 },
  waiting: { alignSelf: "flex-start", flexDirection: "row", alignItems: "center", minHeight: minTap - 4 },
  waitingDot: { width: 8, height: 8, borderRadius: 4 },
  row: { flexDirection: "row", alignItems: "center" },
  rowText: { flex: 1, gap: 2 },
  rowTop: { flexDirection: "row", alignItems: "center", gap: 8 },
  dot: { width: 8, height: 8, borderRadius: 4 },
  chip: { flexDirection: "row", alignItems: "center", minHeight: 34 },
  dock: { position: "absolute", left: 0, right: 0, flexDirection: "row", alignItems: "center" },
  dockButton: { flex: 1, alignItems: "center", justifyContent: "center" },
  searchRow: { flex: 1, flexDirection: "row", alignItems: "center" },
});
