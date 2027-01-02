import type { AvatarDecoratorTone, ClientKernel } from "@opensecond/client-kernel";
import { formatLocationLine } from "@opensecond/client-sync/unifiedList";
import { useMemo, useState, type ComponentRef, type RefObject, type ReactNode } from "react";
import { Pressable, ScrollView, StyleSheet, TextInput, View } from "react-native";
import type { SpaceView } from "@/api";
import { shortAgo } from "@/features/chat/rooms";
import {
  matchAvatarDecorators,
  renderIsolatedContribution,
  resolveAvatarDecoratorBadge,
  useAvatarDecorators,
  type ActiveAvatarDecoratorPopover,
  type MobileAvatarDecoratorContext,
  type MobileAvatarDecoratorEntry,
} from "@/plugins/contributions";
import { minTap, useTheme } from "@/theme";
import { Icon, TeammateAvatar, Text } from "@/ui";
import { FaceRing } from "./FaceRing";
import { GroupRing } from "./GroupRing";
import { ProviderCircle } from "./ProviderCircle";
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
  avatarDecorators,
  kernel,
  onOpenAvatarPopover,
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
  avatarDecorators?: readonly MobileAvatarDecoratorEntry[];
  kernel?: ClientKernel;
  onOpenAvatarPopover?: (popover: ActiveAvatarDecoratorPopover) => void;
}) {
  const { colors, warm } = useTheme();
  const [localPopoverOpen, setLocalPopoverOpen] = useState(false);
  const subscribedDecorators = useAvatarDecorators(kernel);
  const decorators = avatarDecorators ?? subscribedDecorators;
  const decoratorContext = useMemo<MobileAvatarDecoratorContext>(
    () => ({
      row,
      roomId: row.room,
      agentId: row.agentId ?? null,
      kind: row.kind,
      onPress: onRingPress ?? onPress,
    }),
    [row, onRingPress, onPress],
  );
  const matchedDecorators = useMemo(
    () => (decorators.length > 0 ? matchAvatarDecorators(decorators, decoratorContext) : []),
    [decorators, decoratorContext],
  );
  const popoverEntry = useMemo(
    () => matchedDecorators.find((entry) => typeof entry.value.renderPopover === "function") ?? null,
    [matchedDecorators],
  );
  const resolvedBadge = useMemo(
    () => (matchedDecorators.length > 0 ? resolveAvatarDecoratorBadge(matchedDecorators, decoratorContext) : null),
    [matchedDecorators, decoratorContext],
  );
  const customRing = useMemo(() => {
    for (const entry of matchedDecorators) {
      if (!entry.value.renderRing) continue;
      const node = renderIsolatedContribution(
        entry.pluginId,
        `avatar-ring:${entry.id}`,
        () => entry.value.renderRing!(decoratorContext),
        true,
      );
      if (node !== null) return node;
    }
    return null;
  }, [matchedDecorators, decoratorContext]);
  const effectiveRingPress = popoverEntry
    ? () => {
        if (onOpenAvatarPopover) {
          onOpenAvatarPopover({ entry: popoverEntry, context: decoratorContext });
        } else {
          setLocalPopoverOpen((cur) => !cur);
        }
      }
    : (onRingPress ?? onPress);
  const ago = shortAgo(row.lastAt);
  const attn = rowAttention(row, muted);
  const isNeedsYou = !row.isIssues && (row.unifiedStatus === "needs_you" || attn?.kind === "waiting");
  const isWorking = !isNeedsYou && (row.unifiedStatus === "working" || row.state === "working");
  const unreadCount = !isNeedsYou && attn?.kind === "unread" ? attn.count : 0;
  const hasDraft = Boolean(draftPreview) && !matchedSnippet;
  const isModelCircle = row.circleOwner === "model";
  const isBotCircle = row.circleOwner === "bot" || (row.circleOwner == null && row.role !== null);
  const isChannelTitle =
    !isModelCircle && !isBotCircle && row.unifiedKind !== "direct_thread" && row.unifiedKind !== "bot_thread" && row.kind === "channel";
  const locationLine = formatLocationLine({
    projectName: row.projectName ?? null,
    deviceName: row.deviceName ?? null,
    deviceIsCloud: Boolean(row.deviceIsCloud),
  });
  const hasPr = row.prNumber != null;
  const hasMetaRow = Boolean(locationLine) || hasPr;
  const line = matchedSnippet
    ? matchedSnippet
    : isNeedsYou
      ? (row.waitingPreview ?? row.preview ?? (row.waiting === 1 ? "Waiting on you" : `${row.waiting} waiting on you`))
      : row.preview;
  const statusSpoken = isNeedsYou ? "Needs you" : isWorking ? "Working" : unreadCount > 0 ? `${unreadCount} unread` : null;
  const prSpoken = hasPr ? `PR ${row.prNumber}${row.prState ? ` ${row.prState}` : ""}` : null;
  const label = [
    row.name,
    spaceTag ? `in ${spaceTag}` : null,
    hasDraft ? `draft: ${draftPreview}` : line,
    locationLine,
    prSpoken,
    statusSpoken,
  ]
    .filter(Boolean)
    .join(". ");

  const locationIcon = !row.deviceName && row.deviceIsCloud ? "cloud-outline" : row.deviceName ? "laptop-outline" : "folder-outline";

  const prPillTone =
    row.prState === "merged"
      ? { bg: colors.statusInfoBg ?? colors.surfaceL3, ink: colors.statusInfoText ?? colors.textSecondary }
      : row.prState === "open"
        ? { bg: colors.statusSuccessBg ?? colors.surfaceL3, ink: colors.statusSuccessText ?? colors.textSecondary }
        : { bg: colors.surfaceL3, ink: colors.textTertiary };

  const textContent = (
    <View style={styles.rowText}>
      <View style={styles.line}>
        <Text numberOfLines={1} style={[styles.name, { color: colors.text }]}>
          {isChannelTitle ? "# " : ""}
          <HighlightedText text={row.name} query={query} highlightColor={warm.chipSelectedInk} />
          {spaceTag ? <Text style={[styles.spaceTag, { color: colors.textTertiary }]}>{`  ${spaceTag}`}</Text> : null}
        </Text>
        {isNeedsYou ? (
          <View
            testID={`home-row-status-needs-${row.room}`}
            accessible
            accessibilityRole="text"
            accessibilityLabel="Needs you"
            style={styles.statusInline}
          >
            <View testID={`home-row-dot-${row.room}`} style={[styles.dot, { backgroundColor: warm.sun }]} />
            <Text style={[styles.statusText, { color: warm.waitingInk }]}>Needs you</Text>
          </View>
        ) : isWorking ? (
          <View
            testID={`home-row-status-working-${row.room}`}
            accessible
            accessibilityRole="text"
            accessibilityLabel="Working"
            style={styles.statusInline}
          >
            <View style={[styles.dot, { backgroundColor: warm.work }]} />
            <Text style={[styles.statusText, { color: warm.work }]}>Working</Text>
          </View>
        ) : ago ? (
          <Text style={[styles.time, { color: unreadCount > 0 ? warm.chipSelectedInk : colors.textTertiary }]}>{ago}</Text>
        ) : null}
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
        {unreadCount > 0 ? (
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
      {hasMetaRow ? (
        <View testID={`home-row-meta-${row.room}`} style={styles.metaLine}>
          <View style={styles.metaLeft}>
            {locationLine ? (
              <>
                <Icon name={locationIcon} size={12.5} color={colors.textTertiary} />
                <Text numberOfLines={1} style={[styles.metaText, { color: colors.textTertiary }]}>
                  <HighlightedText text={locationLine} query={query} highlightColor={warm.chipSelectedInk} />
                </Text>
              </>
            ) : null}
          </View>
          {hasPr ? (
            <View
              testID={`home-row-pr-${row.room}`}
              accessible
              accessibilityRole="text"
              accessibilityLabel={prSpoken ?? `PR ${row.prNumber}`}
              style={[styles.prPill, { backgroundColor: prPillTone.bg }]}
            >
              <Icon name="git-pull-request-outline" size={11} color={prPillTone.ink} />
              <Text style={[styles.prText, { color: prPillTone.ink }]}>{row.prNumber}</Text>
            </View>
          ) : null}
        </View>
      ) : null}
    </View>
  );

  const badgeToneColors = (tone: AvatarDecoratorTone | undefined) => {
    switch (tone) {
      case "danger":
        return { bg: colors.danger ?? "#D93838", fg: "#FFFFFF" };
      case "warn":
        return { bg: warm.sun, fg: warm.sunInk };
      case "success":
        return { bg: warm.okDot, fg: "#FFFFFF" };
      case "accent":
        return { bg: colors.accent ?? warm.sun, fg: colors.onAccent ?? warm.sunInk };
      default:
        return { bg: colors.surfaceL3, fg: colors.text };
    }
  };

  const baseAvatar = isModelCircle ? (
    <ProviderCircle provider={row.circleProvider} title={row.name} room={row.room} onPress={popoverEntry ? effectiveRingPress : onPress} />
  ) : isBotCircle ? (
    <FaceRing
      role={row.role ?? "coder"}
      name={row.name}
      room={row.room}
      ring={ring}
      lead={row.role === "lead"}
      asleep={row.state === "sleep"}
      onPress={effectiveRingPress}
    />
  ) : (
    <GroupRing
      room={row.room}
      name={row.name}
      faces={row.groupFaces ?? []}
      memberNames={row.groupMemberNames}
      spaceTag={spaceTag}
      ring={groupRing}
      onPress={effectiveRingPress}
    />
  );

  const avatarNode =
    customRing !== null ? (
      <Pressable
        testID={`home-row-decorator-ring-${row.room}`}
        onPress={effectiveRingPress}
        accessibilityRole="button"
        accessibilityLabel={resolvedBadge?.badge.label ?? row.name}
      >
        {customRing}
      </Pressable>
    ) : (
      baseAvatar
    );

  const decoratedAvatar = resolvedBadge ? (
    <View style={styles.avatarDecoratedWrap}>
      {avatarNode}
      <View
        testID={`home-row-decorator-badge-${row.room}`}
        pointerEvents="none"
        accessible
        accessibilityLabel={
          resolvedBadge.badge.label ?? (resolvedBadge.badge.count != null ? String(resolvedBadge.badge.count) : undefined)
        }
        style={[
          resolvedBadge.badge.count != null || resolvedBadge.badge.label ? styles.decoratorBadgePill : styles.decoratorBadgeDot,
          { backgroundColor: badgeToneColors(resolvedBadge.badge.tone).bg, borderColor: warm.paper ?? colors.surfaceL3 },
        ]}
      >
        {resolvedBadge.badge.count != null || resolvedBadge.badge.label ? (
          <Text style={[styles.decoratorBadgeText, { color: badgeToneColors(resolvedBadge.badge.tone).fg }]}>
            {resolvedBadge.badge.count != null
              ? resolvedBadge.badge.count > 99
                ? "99+"
                : String(resolvedBadge.badge.count)
              : resolvedBadge.badge.label}
          </Text>
        ) : null}
      </View>
    </View>
  ) : (
    avatarNode
  );

  const localPopoverNode =
    !onOpenAvatarPopover && popoverEntry && localPopoverOpen
      ? renderIsolatedContribution(popoverEntry.pluginId, `avatar-popover:${popoverEntry.id}`, () =>
          popoverEntry.value.renderPopover!({
            ...decoratorContext,
            isOpen: true,
            onClose: () => setLocalPopoverOpen(false),
          }),
        )
      : null;

  return (
    <View testID={`home-row-container-${row.room}`} style={styles.row}>
      {decoratedAvatar}
      <Pressable
        testID={`home-row-${row.room}`}
        onPress={onPress}
        accessibilityRole="button"
        accessibilityLabel={label}
        style={({ pressed }) => [styles.rowBody, { backgroundColor: pressed ? colors.surfaceL3 : "transparent" }]}
      >
        {textContent}
      </Pressable>
      {localPopoverNode}
    </View>
  );
}

/**
 * Inline collapsible fold for idle/tucked bots (`[stacked mini bot faces] N more bots ⌄`).
 */
export function QuietBotsFold({
  rows,
  open,
  onToggle,
  renderRow,
}: {
  rows: readonly HomeRow[];
  open: boolean;
  onToggle: () => void;
  renderRow: (row: HomeRow) => ReactNode;
}) {
  const { colors, warm } = useTheme();
  if (rows.length === 0) return null;
  const label = `${rows.length} more ${rows.length === 1 ? "bot" : "bots"}`;
  const preview = rows.slice(0, 3);
  return (
    <View style={styles.foldSection}>
      <Pressable
        testID="home-fold-quiet-bots"
        onPress={onToggle}
        accessibilityRole="button"
        accessibilityState={{ expanded: open }}
        accessibilityLabel={label}
        style={({ pressed }) => [styles.foldRow, pressed && { backgroundColor: colors.surfaceL3 }]}
      >
        <View style={styles.stackedFaces}>
          {preview.map((bot, idx) => (
            <View
              key={bot.key}
              style={[styles.stackedFaceItem, { borderColor: warm.paper, marginLeft: idx === 0 ? 0 : -8, zIndex: preview.length - idx }]}
            >
              <TeammateAvatar role={bot.role ?? "coder"} name={bot.name} state="idle" size={22} />
            </View>
          ))}
        </View>
        <Text style={[styles.foldLabel, { color: colors.textSecondary }]}>{label}</Text>
        <Icon name={open ? "chevron-up" : "chevron-down"} size={16} color={colors.textTertiary} />
      </Pressable>
      {open ? <View style={styles.foldList}>{rows.map(renderRow)}</View> : null}
    </View>
  );
}

/**
 * Inline collapsible fold for settled/finished threads (`Finished (N) ⌄`).
 */
export function FinishedFold({
  rows,
  open,
  onToggle,
  renderRow,
}: {
  rows: readonly HomeRow[];
  open: boolean;
  onToggle: () => void;
  renderRow: (row: HomeRow) => ReactNode;
}) {
  const { colors } = useTheme();
  if (rows.length === 0) return null;
  const label = `Finished (${rows.length})`;
  return (
    <View style={styles.foldSection}>
      <Pressable
        testID="home-fold-finished"
        onPress={onToggle}
        accessibilityRole="button"
        accessibilityState={{ expanded: open }}
        accessibilityLabel={label}
        style={({ pressed }) => [styles.foldRow, pressed && { backgroundColor: colors.surfaceL3 }]}
      >
        <Text style={[styles.foldLabel, { color: colors.textSecondary }]}>{label}</Text>
        <Icon name={open ? "chevron-up" : "chevron-down"} size={16} color={colors.textTertiary} />
      </Pressable>
      {open ? <View style={styles.foldList}>{rows.map(renderRow)}</View> : null}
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
  row: {
    flexDirection: "row",
    alignItems: "center",
    gap: 14,
    minHeight: 74,
    paddingVertical: 10,
    paddingHorizontal: 4,
    borderRadius: 16,
  },
  rowBody: { flex: 1, alignSelf: "stretch", justifyContent: "center", borderRadius: 14, paddingHorizontal: 4 },
  rowText: { flex: 1, minWidth: 0, justifyContent: "center" },
  line: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 10 },
  name: { flex: 1, fontSize: 17, lineHeight: 22, fontWeight: "600", letterSpacing: -0.37 },
  spaceTag: { fontSize: 13.5, lineHeight: 18, fontWeight: "400", letterSpacing: -0.1 },
  time: { fontSize: 13.5, lineHeight: 18 },
  statusInline: { flexDirection: "row", alignItems: "center", gap: 5 },
  statusText: { fontSize: 13, lineHeight: 17, fontWeight: "600" },
  preview: { flex: 1, fontSize: 15, lineHeight: 21, marginTop: 2 },
  metaLine: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8, marginTop: 4 },
  metaLeft: { flex: 1, minWidth: 0, flexDirection: "row", alignItems: "center", gap: 5 },
  metaText: { flexShrink: 1, fontSize: 12.5, lineHeight: 16 },
  prPill: {
    flexDirection: "row",
    alignItems: "center",
    gap: 3,
    paddingHorizontal: 6,
    paddingVertical: 1.5,
    borderRadius: 999,
  },
  prText: {
    fontSize: 11.5,
    lineHeight: 15,
    fontWeight: "600",
    fontVariant: ["tabular-nums"],
  },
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
  foldSection: { marginTop: 4 },
  foldRow: {
    minHeight: minTap,
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    paddingHorizontal: 8,
    borderRadius: 14,
  },
  stackedFaces: { flexDirection: "row", alignItems: "center" },
  stackedFaceItem: {
    borderRadius: 999,
    borderWidth: 2,
    overflow: "hidden",
  },
  foldLabel: { flex: 1, fontSize: 14.5, lineHeight: 19, fontWeight: "500" },
  foldList: { paddingTop: 2 },
  chip: { flexDirection: "row", alignItems: "center", minHeight: 34 },
  avatarDecoratedWrap: { position: "relative" },
  decoratorBadgePill: {
    position: "absolute",
    right: -2,
    bottom: -2,
    minWidth: 18,
    height: 18,
    paddingHorizontal: 5,
    borderRadius: 99,
    borderWidth: 1.5,
    alignItems: "center",
    justifyContent: "center",
  },
  decoratorBadgeDot: {
    position: "absolute",
    right: 0,
    bottom: 0,
    width: 11,
    height: 11,
    borderRadius: 99,
    borderWidth: 1.5,
  },
  decoratorBadgeText: {
    fontSize: 10.5,
    lineHeight: 13,
    fontWeight: "700",
    fontVariant: ["tabular-nums"],
  },
});
