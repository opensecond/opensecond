import type { ComponentRef, RefObject } from "react";
import { Pressable, ScrollView, StyleSheet, TextInput, View } from "react-native";
import type { SpaceView } from "@/api";
import { shortAgo } from "@/features/chat/rooms";
import { minTap, useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import { FaceRing } from "./FaceRing";
import { GroupRing } from "./GroupRing";
import { rowAttention, splitHighlight, type HomeRow } from "./model";
import type { GroupRingSummary, TeammateRingSummary } from "./rings";

function HighlightedText({ text, query, highlightColor }: { text: string; query?: string; highlightColor: string }) {
  const parts = splitHighlight(text, query ?? "");
  if (parts.length === 1 && !parts[0]?.match) return <>{text}</>;
  return (
    <>
      {parts.map((part, idx) =>
        part.match ? (
          <Text key={idx} style={{ color: highlightColor, fontWeight: "600" }}>
            {part.text}
          </Text>
        ) : (
          <Text key={idx}>{part.text}</Text>
        ),
      )}
    </>
  );
}

/**
 * Inline live search field with a Cancel action that clears the query and closes search mode.
 */
export function ChatsSearchBar({
  inputRef,
  value,
  placeholder,
  accessibilityLabel,
  searching,
  onFocus,
  onChangeText,
  onCancel,
  onClear,
}: {
  inputRef?: RefObject<ComponentRef<typeof TextInput> | null>;
  value: string;
  placeholder: string;
  accessibilityLabel: string;
  searching: boolean;
  onFocus: () => void;
  onChangeText: (text: string) => void;
  onCancel: () => void;
  onClear: () => void;
}) {
  const { colors, warm } = useTheme();
  return (
    <View testID="chats-search-row" style={styles.searchOuter}>
      <View style={[styles.searchBox, { backgroundColor: colors.surfaceL3 }]}>
        <Icon name="search-outline" size={18} color={colors.textSecondary} />
        <TextInput
          ref={inputRef}
          testID="chats-search-input"
          value={value}
          onFocus={onFocus}
          onChangeText={onChangeText}
          placeholder={placeholder}
          placeholderTextColor={colors.textTertiary}
          accessibilityLabel={accessibilityLabel}
          returnKeyType="search"
          autoCorrect={false}
          autoCapitalize="none"
          style={[styles.flex, styles.searchInput, { color: colors.text }]}
        />
        {value !== "" ? (
          <Pressable
            testID="chats-search-clear"
            onPress={onClear}
            accessibilityRole="button"
            accessibilityLabel="Clear search"
            style={styles.clearButton}
          >
            <Icon name="close-circle" size={18} color={colors.textTertiary} />
          </Pressable>
        ) : null}
      </View>
      {searching ? (
        <Pressable
          testID="chats-search-cancel"
          onPress={onCancel}
          accessibilityRole="button"
          accessibilityLabel="Cancel search"
          style={styles.cancelButton}
        >
          <Text style={[styles.cancelText, { color: warm.chipSelectedInk }]}>Cancel</Text>
        </Pressable>
      ) : null}
    </View>
  );
}

/**
 * Horizontal Space filter chips on Chats: All, each Space with its active count, and a trailing + chip to add a Space.
 */
export function SpaceChipsRow({
  spaces,
  counts,
  value,
  onChange,
  onAddSpace,
}: {
  spaces: readonly SpaceView[];
  counts: ReadonlyMap<number, number>;
  value: number | null;
  onChange: (space: number | null) => void;
  onAddSpace: () => void;
}) {
  const { colors, warm } = useTheme();
  return (
    <ScrollView
      horizontal
      testID="chats-space-chips"
      showsHorizontalScrollIndicator={false}
      keyboardShouldPersistTaps="handled"
      accessibilityRole="tablist"
      accessibilityLabel="Show chats from"
      style={styles.chipsScroll}
      contentContainerStyle={styles.chipsContent}
    >
      <Pressable
        testID="space-chip-all"
        onPress={() => onChange(null)}
        accessibilityRole="tab"
        accessibilityState={{ selected: value === null }}
        accessibilityLabel="All Spaces"
        style={styles.chipTouch}
      >
        <View style={[styles.chipPill, { backgroundColor: value === null ? warm.chipSelectedBg : warm.chipBg }]}>
          <Text style={[styles.chipLabel, { color: value === null ? warm.chipSelectedInk : colors.textSecondary }]}>All</Text>
        </View>
      </Pressable>
      {spaces.map((space) => {
        const selected = value === space.id;
        const count = counts.get(space.id) ?? 0;
        const spoken = count > 0 ? `${space.name}, ${count} ${count === 1 ? "chat" : "chats"} with something new` : space.name;
        return (
          <Pressable
            key={space.id}
            testID={`space-chip-${space.id}`}
            onPress={() => onChange(space.id)}
            accessibilityRole="tab"
            accessibilityState={{ selected }}
            accessibilityLabel={spoken}
            style={styles.chipTouch}
          >
            <View style={[styles.chipPill, { backgroundColor: selected ? warm.chipSelectedBg : warm.chipBg }]}>
              <Text style={[styles.chipLabel, { color: selected ? warm.chipSelectedInk : colors.textSecondary }]}>{space.name}</Text>
              {count > 0 ? (
                <Text
                  testID={`space-chip-count-${space.id}`}
                  style={[styles.chipCount, { color: selected ? warm.chipSelectedInk : colors.textSecondary }]}
                >
                  {count}
                </Text>
              ) : null}
            </View>
          </Pressable>
        );
      })}
      <Pressable
        testID="space-chip-add"
        onPress={onAddSpace}
        accessibilityRole="button"
        accessibilityLabel="New Space"
        style={styles.chipTouch}
      >
        <View style={[styles.chipPill, styles.chipAddPill, { backgroundColor: warm.chipBg }]}>
          <Icon name="add-outline" size={16} color={colors.textSecondary} />
        </View>
      </Pressable>
    </ScrollView>
  );
}

/**
 * A row of the Chats list: a teammate's face ring or a group's face cluster ring, its name with optional Space
 * disambiguation tag, timestamp, preview/search snippet, and waiting dot or unread count badge.
 * Both agent and group rows share one outer container and text body so every vertical edge aligns.
 */
export function HomeRowView({
  row,
  draftPreview,
  ring,
  groupRing,
  spaceTag,
  query,
  matchedSnippet,
  muted = false,
  onPress,
  onRingPress,
}: {
  row: HomeRow;
  draftPreview?: string | null;
  ring?: TeammateRingSummary | null;
  groupRing?: GroupRingSummary | null;
  spaceTag?: string | null;
  query?: string;
  matchedSnippet?: string | null;
  muted?: boolean;
  onPress: () => void;
  onRingPress?: () => void;
}) {
  const { colors, warm } = useTheme();
  const ago = shortAgo(row.lastAt);
  const attn = rowAttention(row, muted);
  const hasWaitingDot = attn?.kind === "waiting";
  const unreadCount = attn?.kind === "unread" ? attn.count : 0;
  const hasDraft = Boolean(draftPreview) && !matchedSnippet;
  const line = matchedSnippet
    ? matchedSnippet
    : hasWaitingDot
      ? (row.waitingPreview ?? (row.waiting === 1 ? "Waiting on you" : `${row.waiting} waiting on you`))
      : row.preview;
  const label = [
    row.name,
    spaceTag ? `in ${spaceTag}` : null,
    hasDraft ? `draft: ${draftPreview}` : line,
    hasWaitingDot ? "Waiting on you" : unreadCount > 0 ? `${unreadCount} unread` : null,
  ]
    .filter(Boolean)
    .join(". ");

  const textContent = (
    <View style={styles.rowText}>
      <View style={styles.line}>
        <Text numberOfLines={1} style={[styles.name, { color: colors.text }]}>
          {row.kind === "channel" ? "# " : ""}
          <HighlightedText text={row.name} query={query} highlightColor={warm.chipSelectedInk} />
          {spaceTag ? <Text style={[styles.spaceTag, { color: colors.textTertiary }]}>{`  ${spaceTag}`}</Text> : null}
        </Text>
        {ago ? <Text style={[styles.time, { color: attn ? warm.chipSelectedInk : colors.textTertiary }]}>{ago}</Text> : null}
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
          <Text numberOfLines={1} style={[styles.preview, { color: unreadCount > 0 ? colors.text : colors.textSecondary }]}>
            {matchedSnippet ? <HighlightedText text={matchedSnippet} query={query} highlightColor={warm.chipSelectedInk} /> : line}
          </Text>
        ) : (
          <View style={styles.flex} />
        )}
        {hasWaitingDot ? (
          <View
            testID={`home-row-dot-${row.room}`}
            accessible
            accessibilityRole="image"
            accessibilityLabel="Waiting on you"
            style={[styles.dot, { backgroundColor: warm.sun }]}
          />
        ) : unreadCount > 0 ? (
          <View
            testID={`home-row-unread-${row.room}`}
            accessible
            accessibilityRole="text"
            accessibilityLabel={`${unreadCount} unread`}
            style={[styles.unreadBadge, { backgroundColor: warm.sun }]}
          >
            <Text style={[styles.unreadLabel, { color: warm.sunInk }]}>{unreadCount > 99 ? "99+" : unreadCount}</Text>
          </View>
        ) : null}
      </View>
    </View>
  );

  return (
    <View testID={`home-row-container-${row.room}`} style={styles.row}>
      {row.role !== null ? (
        <FaceRing
          role={row.role}
          name={row.name}
          room={row.room}
          ring={ring}
          lead={row.role === "lead"}
          asleep={row.state === "sleep"}
          onPress={onRingPress ?? onPress}
        />
      ) : (
        <GroupRing
          room={row.room}
          name={row.name}
          faces={row.groupFaces ?? []}
          memberNames={row.groupMemberNames}
          spaceTag={spaceTag}
          ring={groupRing}
          onPress={onRingPress ?? onPress}
        />
      )}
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

/**
 * The Spaces switcher used by Apps: All, then each Space as a chip with its colour; the one picked is ink-filled.
 * Hidden while there is only the Personal Space (or a server without Spaces).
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

const styles = StyleSheet.create({
  flex: { flex: 1 },
  searchOuter: {
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
  },
  searchBox: {
    flex: 1,
    minWidth: 0,
    height: minTap,
    borderRadius: 999,
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    paddingLeft: 16,
    paddingRight: 4,
  },
  searchInput: {
    height: minTap,
    fontSize: 16,
    paddingVertical: 0,
  },
  clearButton: {
    width: minTap,
    height: minTap,
    alignItems: "center",
    justifyContent: "center",
  },
  cancelButton: {
    minHeight: minTap,
    paddingHorizontal: 6,
    justifyContent: "center",
  },
  cancelText: {
    fontSize: 16,
    fontWeight: "600",
  },
  chipsScroll: {
    marginHorizontal: -18,
    marginTop: 7,
  },
  chipsContent: {
    paddingHorizontal: 18,
    gap: 7,
    alignItems: "center",
  },
  chipTouch: {
    minWidth: minTap,
    height: minTap,
    justifyContent: "center",
  },
  chipPill: {
    height: 35,
    minWidth: minTap,
    paddingHorizontal: 14,
    borderRadius: 999,
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "center",
    gap: 6,
  },
  chipAddPill: {
    paddingHorizontal: 0,
  },
  chipLabel: {
    fontSize: 15,
    lineHeight: 19,
    fontWeight: "500",
  },
  chipCount: {
    fontSize: 14,
    lineHeight: 18,
    fontWeight: "500",
    fontVariant: ["tabular-nums"],
  },
  row: { flexDirection: "row", alignItems: "center", gap: 14, height: 81, paddingHorizontal: 4, borderRadius: 16 },
  rowBody: { flex: 1, alignSelf: "stretch", justifyContent: "center", borderRadius: 14, paddingHorizontal: 4 },
  rowText: { flex: 1, minWidth: 0, justifyContent: "center" },
  line: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 10 },
  name: { flex: 1, fontSize: 17, lineHeight: 22, fontWeight: "600", letterSpacing: -0.37 },
  spaceTag: { fontSize: 13.5, lineHeight: 18, fontWeight: "400", letterSpacing: -0.1 },
  time: { fontSize: 13.5, lineHeight: 18 },
  preview: { flex: 1, fontSize: 15, lineHeight: 21, marginTop: 2 },
  dot: { width: 8, height: 8, borderRadius: 4 },
  unreadBadge: {
    minWidth: 20,
    height: 20,
    paddingHorizontal: 6,
    borderRadius: 99,
    alignItems: "center",
    justifyContent: "center",
  },
  unreadLabel: {
    fontSize: 12.5,
    lineHeight: 15,
    fontWeight: "700",
    fontVariant: ["tabular-nums"],
  },
  chip: { flexDirection: "row", alignItems: "center", minHeight: 34 },
});
