import { Pressable, ScrollView, StyleSheet, TextInput, View } from "react-native";
import type { SpaceView } from "@/api";
import { shortAgo } from "@/features/chat/rooms";
import { ChannelIcon } from "@/features/notifications/ChannelIcon";
import { minTap, useTheme } from "@/theme";
import { GlassCircle, GlassPill, Icon, Text } from "@/ui";
import { FaceRing } from "./FaceRing";
import { DOCK_ITEMS, waitingPill, type HomeRow } from "./model";
import type { TeammateRingSummary } from "./rings";

/**
 * The Waiting pill at the top of the home list: a full-width capsule edged in the sun, the sun dot, "Waiting (N)" and
 * who waits, and a tap to the deck where each waiting thing is a card to swipe or hold to approve. Nothing is drawn at
 * all while nothing waits.
 */
export function WaitingPill({ count, summary, onPress }: { count: number; summary?: string | null; onPress: () => void }) {
  const { colors, warm } = useTheme();
  const pill = waitingPill(count);
  if (!pill) return null;
  return (
    <Pressable
      testID="home-waiting-pill"
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={summary ? `${pill.accessibilityLabel} ${summary}.` : pill.accessibilityLabel}
      style={({ pressed }) => [
        styles.waiting,
        {
          backgroundColor: pressed ? warm.sunSoft : warm.sunFill,
          borderColor: warm.sunLine,
          borderRadius: warm.pillRadius,
        },
      ]}
    >
      <View testID="home-waiting-dot" style={[styles.dot, { backgroundColor: warm.sun }]} />
      <Text numberOfLines={1} style={[styles.waitingText, { color: colors.textSecondary }]}>
        <Text style={[styles.waitingText, styles.waitingCount, { color: warm.waitingInk }]}>{pill.label}</Text>
        {summary ? ` · ${summary}` : ""}
      </Text>
      <Icon name="chevron-forward" size={16} color={warm.waitingInk} />
    </Pressable>
  );
}

/** Calm pill on Home opening the Space-native Teammates view. */
export function TeamDrawerPill({
  total,
  tucked,
  warnings,
  brakes,
  onPress,
}: {
  total: number;
  tucked: number;
  warnings: number;
  brakes: number;
  onPress: () => void;
}) {
  const { colors, warm } = useTheme();
  if (tucked <= 0 && total <= 1) return null;
  const label = `Teammates · ${total}`;
  const dotColor = brakes > 0 ? colors.danger : warnings > 0 ? warm.sun : null;
  return (
    <Pressable
      testID="home-team-pill"
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={label}
      style={({ pressed }) => [
        styles.waiting,
        {
          backgroundColor: pressed ? colors.surfaceL3 : colors.surface,
          borderColor: brakes > 0 ? colors.danger : warnings > 0 ? warm.sunLine : colors.borderDefault,
          borderRadius: warm.pillRadius,
          height: 42,
        },
      ]}
    >
      {dotColor ? (
        <View style={[styles.dot, { backgroundColor: dotColor }]} />
      ) : (
        <Icon name="people-outline" size={16} color={colors.textSecondary} />
      )}
      <Text numberOfLines={1} style={[styles.waitingText, { color: colors.text }]}>
        {label}
      </Text>
      <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
    </Pressable>
  );
}

/**
 * A row of the home list: a teammate's face (or a channel's own icon), its name and when it last spoke, then its last
 * line (or what it waits on) and, at the right, a sun dot while it waits on you. No dividers: the faces hold the rhythm.
 */
export function HomeRowView({
  row,
  draftPreview,
  ring,
  onPress,
  onRingPress,
}: {
  row: HomeRow;
  draftPreview?: string | null;
  ring?: TeammateRingSummary | null;
  onPress: () => void;
  onRingPress?: () => void;
}) {
  const { colors, warm } = useTheme();
  const ago = shortAgo(row.lastAt);
  const waiting = row.waiting > 0;
  const hasDraft = Boolean(draftPreview);
  const line = waiting ? (row.waitingPreview ?? (row.waiting === 1 ? "Waiting on you" : `${row.waiting} waiting on you`)) : row.preview;
  const label = [row.name, hasDraft ? `draft: ${draftPreview}` : waiting ? `waiting on you: ${line}` : row.preview]
    .filter(Boolean)
    .join(", ");
  const textContent = (
    <View style={styles.rowText}>
      <View style={styles.line}>
        <Text numberOfLines={1} style={[styles.name, { color: colors.text }]}>
          {row.kind === "channel" ? `# ${row.name}` : row.name}
        </Text>
        {ago ? <Text style={[styles.time, { color: colors.textTertiary }]}>{ago}</Text> : null}
      </View>
      <View style={styles.line}>
        {hasDraft ? (
          <Text testID={`home-row-draft-${row.room}`} numberOfLines={1} style={[styles.preview, { color: colors.textSecondary }]}>
            <Text weight="600" style={{ color: colors.text }}>
              {"Draft: "}
            </Text>
            {draftPreview}
          </Text>
        ) : line ? (
          <Text numberOfLines={1} style={[styles.preview, { color: colors.textSecondary }]}>
            {line}
          </Text>
        ) : (
          <View style={styles.flex} />
        )}
        {waiting ? (
          <View
            testID={`home-row-dot-${row.room}`}
            accessible
            accessibilityRole="image"
            accessibilityLabel="Waiting on you"
            style={[styles.dot, { backgroundColor: warm.sun }]}
          />
        ) : null}
      </View>
    </View>
  );

  if (row.role !== null) {
    return (
      <View style={styles.row}>
        <FaceRing
          role={row.role}
          name={row.name}
          room={row.room}
          ring={ring}
          lead={row.role === "lead"}
          asleep={row.state === "sleep"}
          onPress={onRingPress ?? onPress}
        />
        <Pressable
          testID={`home-row-${row.room}`}
          onPress={onPress}
          accessibilityRole="button"
          accessibilityLabel={label}
          style={({ pressed }) => [styles.rowBody, { backgroundColor: pressed ? colors.surfaceL3 : "transparent" }]}
        >
          {textContent}
        </Pressable>
      </View>
    );
  }

  return (
    <Pressable
      testID={`home-row-${row.room}`}
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={label}
      style={({ pressed }) => [styles.row, { backgroundColor: pressed ? colors.surfaceL3 : "transparent" }]}
    >
      <ChannelIcon room={row.room} name={row.name} icon={row.icon} working={row.state === "working"} size={50} />
      {textContent}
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
 * The floating dock: a glass circle for Apps, and Search as a glass capsule you type into; the list below filters as you
 * type. Its own glass floats over the list's end, so nothing else holds the bottom of the screen.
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
  const { colors, warm } = useTheme();
  const [apps, search] = DOCK_ITEMS;
  return (
    <View testID="home-dock" pointerEvents="box-none" style={[styles.dock, { bottom: Math.max(bottom - 4, 12) }]}>
      <GlassCircle testID="home-dock-apps" icon={apps.icon} label={apps.label} onPress={onApps} size={warm.dockHeight} />
      <GlassPill style={[styles.flex, { height: warm.dockHeight }]}>
        <View style={styles.searchRow}>
          <Icon name={search.icon} size={18} color={colors.text} />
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
            style={[styles.flex, styles.searchInput, { color: colors.text, minHeight: minTap }]}
          />
        </View>
      </GlassPill>
    </View>
  );
}

const styles = StyleSheet.create({
  flex: { flex: 1 },
  waiting: {
    flexDirection: "row",
    alignItems: "center",
    height: 48,
    gap: 10,
    paddingLeft: 17,
    paddingRight: 13,
    borderWidth: 1,
  },
  waitingText: { flex: 1, fontSize: 15, lineHeight: 20 },
  waitingCount: { fontWeight: "600" },
  row: { flexDirection: "row", alignItems: "center", gap: 14, height: 81, paddingHorizontal: 4, borderRadius: 16 },
  rowBody: { flex: 1, alignSelf: "stretch", justifyContent: "center", borderRadius: 14, paddingHorizontal: 4 },
  rowText: { flex: 1, minWidth: 0, justifyContent: "center" },
  line: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 10 },
  name: { flex: 1, fontSize: 17, lineHeight: 22, fontWeight: "600", letterSpacing: -0.37 },
  time: { fontSize: 13.5, lineHeight: 18 },
  preview: { flex: 1, fontSize: 15, lineHeight: 21, marginTop: 2 },
  dot: { width: 8, height: 8, borderRadius: 4 },
  chip: { flexDirection: "row", alignItems: "center", minHeight: 34 },
  dock: { position: "absolute", left: 18, right: 18, flexDirection: "row", alignItems: "center", gap: 12 },
  searchRow: { flex: 1, flexDirection: "row", alignItems: "center", gap: 11, paddingHorizontal: 19 },
  searchInput: { fontSize: 17 },
});
