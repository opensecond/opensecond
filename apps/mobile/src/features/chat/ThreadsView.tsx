import { FlashList } from "@shopify/flash-list";
import { useMemo, useState } from "react";
import { Modal, Pressable, ScrollView, StyleSheet, TextInput, View, type NativeScrollEvent, type NativeSyntheticEvent } from "react-native";
import Animated, { FadeIn, SlideInRight, useReducedMotion } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { minTap, useTheme } from "@/theme";
import { FloatingTopBar, GlassCircle, Icon, TeammateAvatar, Text, floatingTopInset } from "@/ui";
import { ContextPanel, type ContextPanelProps } from "./ContextPanel";
import {
  THREAD_GROUPS,
  artifactLabel,
  searchThreads,
  threadAge,
  threadSections,
  type ListedThread,
  type ThreadGroup,
  type ThreadSection,
} from "./roomThreads";
import { ArtifactGlyph, THREAD_GLYPH, ThreadGlyph } from "./ThreadGlyphs";
import { TAB_LABEL, otherTab, type ThreadsContextTab } from "./threadsContext";

export interface ThreadsViewProps extends ContextPanelProps {
  visible: boolean;
  onClose: () => void;
  /** The room's threads; null inside a thread, which has none of its own: the page is its Context side alone. */
  threads: readonly ListedThread[] | null;
  onOpenThread: (thread: ListedThread) => void;
  initialTab?: ThreadsContextTab;
  /** Optional custom title (e.g. `"All issues"` inside `# issues`), disabling the Threads/Context switcher. */
  titleOverride?: string;
  /** Optional section order/labels (defaults to `THREAD_GROUPS`). */
  groups?: readonly { key: ThreadGroup; label: string; collapsed: boolean }[];
  /** Optional empty-list message override. */
  emptyMessage?: string;
  /** Optional search placeholder override. */
  searchPlaceholder?: string;
  /** What the search starts with, open (for previews and tests). */
  initialQuery?: string;
  /** How far down it starts, in points (for previews and tests). */
  initialScrollY?: number;
  now?: Date;
}

export type ThreadListItem = { kind: "header"; section: ThreadSection } | { kind: "thread"; thread: ListedThread };

/** Flattens thread sections into FlashList items while preserving folded headers and empty-list behavior. */
export function flattenThreadSections(sections: readonly ThreadSection[], isOpen: (s: ThreadSection) => boolean): ThreadListItem[] {
  if (sections.length === 0) return [];
  const out: ThreadListItem[] = [];
  for (const section of sections) {
    out.push({ kind: "header", section });
    if (isOpen(section)) {
      for (const thread of section.threads) {
        out.push({ kind: "thread", thread });
      }
    }
  }
  return out;
}

export const threadListItemKey = (item: ThreadListItem): string =>
  item.kind === "header" ? `header:${item.section.key}` : `thread:${item.thread.id}`;

export const getThreadListItemType = (item: ThreadListItem): ThreadListItem["kind"] => item.kind;

/** Scrolled this far, the large title has gone under the top bar, which then carries the title itself. */
const TITLE_GONE = 28;
/** How much lower the bar's veil holds once scrolled, so rows fade out before they reach the circles. */
const VEIL_BELOW = 12;

/**
 * The room's threads on a page of their own, over the chat: a glass back circle and a search circle, the title (a tap
 * switches it to the room's Context and back), then the threads in folding sections. It starts afresh each time it opens.
 */
export function ThreadsView({ visible, onClose, ...page }: ThreadsViewProps) {
  return (
    <Modal visible={visible} transparent animationType="fade" onRequestClose={onClose} statusBarTranslucent navigationBarTranslucent>
      <ThreadsPage onClose={onClose} animateEnter {...page} />
    </Modal>
  );
}

export function ThreadsPage({
  onClose,
  threads,
  onOpenThread,
  initialTab = "threads",
  titleOverride,
  groups = THREAD_GROUPS,
  emptyMessage,
  searchPlaceholder = "Search threads",
  initialQuery,
  initialScrollY = 0,
  now = new Date(),
  animateEnter = false,
  ...context
}: Omit<ThreadsViewProps, "visible"> & { animateEnter?: boolean }) {
  const { colors, spacing } = useTheme();
  const insets = useSafeAreaInsets();
  const reduced = useReducedMotion();
  const [tab, setTab] = useState<ThreadsContextTab>(threads === null ? "context" : initialTab);
  // null: the search is closed.
  const [query, setQuery] = useState<string | null>(initialQuery ?? null);
  const [toggled, setToggled] = useState<ReadonlySet<ThreadGroup>>(() => new Set());
  const [scrolled, setScrolled] = useState(initialScrollY > TITLE_GONE);
  const searching = query !== null && query.trim() !== "";
  const sections = useMemo(() => threadSections(searchThreads(threads ?? [], query ?? ""), groups), [threads, query, groups]);
  const listing = tab === "threads";
  // A search opens every section, so no match hides in a folded one.
  const isOpen = (s: ThreadSection) => searching || s.collapsed === toggled.has(s.key);
  const flatItems = flattenThreadSections(sections, isOpen);
  const toggle = (key: ThreadGroup) =>
    setToggled((cur) => {
      const next = new Set(cur);
      if (!next.delete(key)) next.add(key);
      return next;
    });
  const content = { paddingTop: floatingTopInset(insets.top) + 6, paddingBottom: insets.bottom + 32, paddingHorizontal: spacing.xl };
  const scrolling = {
    onScroll: (e: NativeSyntheticEvent<NativeScrollEvent>) => setScrolled(e.nativeEvent.contentOffset.y > TITLE_GONE),
    scrollEventThrottle: 16,
  };
  const titled = {
    label: titleOverride ?? TAB_LABEL[tab],
    other: TAB_LABEL[otherTab(tab)],
    onPress:
      threads === null || titleOverride !== undefined
        ? undefined
        : () => {
            setTab(otherTab(tab));
            setQuery(null);
            // The other side starts at its top.
            setScrolled(false);
          },
  };
  // One title at a time: the large one keeps its place but is gone once the bar has it.
  const title = (
    <View testID="threads-large-title" style={scrolled ? styles.gone : undefined}>
      <PageTitle {...titled} />
    </View>
  );
  const body = (
    <>
      {listing ? (
        <FlashList<ThreadListItem>
          testID="threads-list"
          {...scrolling}
          data={flatItems}
          extraData={{ toggled, searching, now }}
          keyExtractor={threadListItemKey}
          getItemType={getThreadListItemType}
          keyboardShouldPersistTaps="handled"
          keyboardDismissMode="on-drag"
          showsVerticalScrollIndicator={false}
          contentContainerStyle={content}
          ListHeaderComponent={
            <>
              {title}
              {query !== null ? <SearchField query={query} onQuery={setQuery} placeholder={searchPlaceholder} /> : null}
            </>
          }
          ListEmptyComponent={
            <Text tone="secondary" style={styles.empty}>
              {searching
                ? `No ${titleOverride !== undefined ? "issues" : "threads"} match “${query.trim()}”.`
                : (emptyMessage ?? "No threads here yet. Work that gets a thread of its own shows up here.")}
            </Text>
          }
          renderItem={({ item }) =>
            item.kind === "header" ? (
              <SectionHeader
                section={item.section}
                open={isOpen(item.section)}
                onPress={searching ? undefined : () => toggle(item.section.key)}
              />
            ) : (
              <ThreadRow thread={item.thread} now={now} onPress={() => onOpenThread(item.thread)} />
            )
          }
        />
      ) : (
        <ScrollView testID="threads-context" {...scrolling} showsVerticalScrollIndicator={false} contentContainerStyle={content}>
          {title}
          <View style={styles.context}>
            <ContextPanel {...context} />
          </View>
        </ScrollView>
      )}
      <FloatingTopBar
        left={<GlassCircle testID="threads-back" icon="chevron-back" label="Back to the chat" onPress={onClose} />}
        center={
          scrolled ? (
            <Animated.View entering={reduced ? undefined : FadeIn.duration(140)}>
              <PageTitle {...titled} compact />
            </Animated.View>
          ) : undefined
        }
        below={scrolled ? VEIL_BELOW : 0}
        right={
          listing ? (
            <GlassCircle
              testID="threads-search"
              icon={query === null ? "search-outline" : "close"}
              label={query === null ? "Search threads" : "Close search"}
              onPress={() => setQuery(query === null ? "" : null)}
            />
          ) : undefined
        }
      />
    </>
  );
  if (animateEnter) {
    return (
      <Animated.View
        testID="threads-view"
        entering={reduced ? undefined : SlideInRight.duration(260)}
        accessibilityViewIsModal
        style={[styles.page, { backgroundColor: colors.background }]}
      >
        {body}
      </Animated.View>
    );
  }
  return (
    <View testID="threads-view" style={[styles.page, { backgroundColor: colors.background }]}>
      {body}
    </View>
  );
}

/** The page's title, large at the head of the page or compact in its top bar; a tap switches the page to its other side. */
function PageTitle({ label, other, onPress, compact }: { label: string; other: string; onPress?: () => void; compact?: boolean }) {
  const { colors } = useTheme();
  return (
    <Pressable
      testID={compact ? "threads-bar-title" : "threads-title"}
      onPress={onPress}
      disabled={!onPress}
      accessibilityRole={onPress ? "button" : "header"}
      accessibilityLabel={label}
      accessibilityHint={onPress ? `Switches to ${other}` : undefined}
      hitSlop={6}
      style={({ pressed }) => [styles.title, compact && styles.barTitle, pressed && styles.pressed]}
    >
      <Text
        numberOfLines={1}
        maxFontSizeMultiplier={compact ? 1.3 : undefined}
        style={[compact ? styles.barTitleWords : styles.titleWords, { color: colors.text }]}
      >
        {label}
      </Text>
      {onPress ? <Icon name="chevron-expand" size={compact ? 17 : 22} color={colors.text} /> : null}
    </Pressable>
  );
}

function SearchField({
  query,
  onQuery,
  placeholder = "Search threads",
}: {
  query: string;
  onQuery: (query: string) => void;
  placeholder?: string;
}) {
  const { colors } = useTheme();
  return (
    <View style={[styles.search, { backgroundColor: colors.controlFill, borderColor: colors.borderDefault }]}>
      <Icon name="search-outline" size={17} color={colors.textSecondary} />
      <TextInput
        testID="threads-search-input"
        value={query}
        onChangeText={onQuery}
        autoFocus
        placeholder={placeholder}
        placeholderTextColor={colors.textTertiary}
        accessibilityLabel={placeholder}
        returnKeyType="search"
        autoCorrect={false}
        clearButtonMode="while-editing"
        style={[styles.searchInput, { color: colors.text }]}
      />
    </View>
  );
}

/** "Waiting on you · 1 ⌄": a tap folds or opens the section. */
function SectionHeader({ section, open, onPress }: { section: ThreadSection; open: boolean; onPress?: () => void }) {
  const { colors } = useTheme();
  const count = section.threads.length;
  return (
    <Pressable
      testID={`threads-section-${section.key}`}
      onPress={onPress}
      disabled={!onPress}
      accessibilityRole="button"
      accessibilityState={{ expanded: open }}
      accessibilityLabel={`${section.label}, ${count}`}
      style={({ pressed }) => [styles.section, pressed && styles.pressed]}
    >
      <Text style={[styles.sectionWords, { color: colors.textTertiary }]}>{`${section.label} · ${count}`}</Text>
      <Icon name={open ? "chevron-down" : "chevron-forward"} size={14} color={colors.textTertiary} />
    </Pressable>
  );
}

/**
 * One thread: its mark, its name and age, its line, and, where it produced something, a pill counting it, hung from the
 * mark by a thin line. A resolved one is its mark, name and age alone. The whole row opens its conversation.
 */
function ThreadRow({ thread, now, onPress }: { thread: ListedThread; now: Date; onPress: () => void }) {
  const { colors } = useTheme();
  const age = threadAge(thread.lastAt, now);
  const resolved = thread.group === "resolved";
  const line = resolved ? null : thread.line;
  const pill = !resolved && thread.artifacts > 0 ? artifactLabel(thread.artifacts) : null;
  const pillGround = colors.surfaceL3;
  return (
    <Pressable
      testID={`thread-row-${thread.id}`}
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={[thread.title, line, age, pill].filter(Boolean).join(", ")}
      accessibilityHint="Opens its conversation"
      style={({ pressed }) => [styles.row, pressed && styles.pressed]}
    >
      <View style={styles.mark}>
        <ThreadGlyph group={thread.group} />
      </View>
      {pill ? (
        <View
          testID={`thread-connector-${thread.id}`}
          pointerEvents="none"
          style={[styles.connector, { borderColor: colors.borderHeavy }]}
        />
      ) : null}
      <View style={styles.words}>
        <View style={styles.head}>
          <Text numberOfLines={1} style={[styles.name, { color: colors.text }]}>
            {thread.title}
          </Text>
          {age ? <Text style={[styles.age, { color: colors.textTertiary }]}>{age}</Text> : null}
        </View>
        {line !== null ? (
          <Text testID={`thread-line-${thread.id}`} numberOfLines={1} style={[styles.line, { color: colors.textSecondary }]}>
            {line}
          </Text>
        ) : null}
        {pill ? (
          <View testID={`thread-artifacts-${thread.id}`} style={[styles.pill, { backgroundColor: pillGround }]}>
            <ArtifactGlyph color={colors.textSecondary} ground={pillGround} />
            <Text maxFontSizeMultiplier={1.3} style={[styles.pillWords, { color: colors.textSecondary }]}>
              {pill}
            </Text>
          </View>
        ) : null}
      </View>
      {thread.assigneeRole ? (
        <View style={styles.assignee}>
          <TeammateAvatar role={thread.assigneeRole} name={thread.assigneeName ?? ""} size={30} />
        </View>
      ) : null}
    </Pressable>
  );
}

const PILL_HEIGHT = 28;
const ROW_PAD = 11;
const NAME_LINE = 23;
/** The mark sits centred on the name's line. */
const MARK_TOP = (NAME_LINE - THREAD_GLYPH) / 2;
const WORDS_GAP = 13;
const CONNECTOR = 1.5;

const styles = StyleSheet.create({
  page: { flex: 1 },
  pressed: { opacity: 0.6 },
  title: { flexDirection: "row", alignItems: "center", alignSelf: "flex-start", gap: 8, minHeight: minTap },
  titleWords: { fontSize: 28, lineHeight: 34, fontWeight: "700", letterSpacing: -0.6 },
  gone: { opacity: 0 },
  barTitle: { alignSelf: "center", gap: 2 },
  barTitleWords: { flexShrink: 1, fontSize: 17, lineHeight: 22, fontWeight: "600", letterSpacing: -0.35 },
  search: { flexDirection: "row", alignItems: "center", gap: 9, borderRadius: 999, borderWidth: 1, paddingHorizontal: 14, marginTop: 10 },
  searchInput: { flex: 1, minHeight: minTap, fontSize: 16 },
  empty: { paddingTop: 16 },
  context: { paddingTop: 12 },
  section: { flexDirection: "row", alignItems: "center", alignSelf: "flex-start", gap: 7, minHeight: minTap, marginTop: 12 },
  sectionWords: { fontSize: 15, lineHeight: 20, fontWeight: "500" },
  row: { flexDirection: "row", gap: WORDS_GAP, paddingVertical: ROW_PAD },
  mark: { width: THREAD_GLYPH, paddingTop: MARK_TOP },
  // From under the mark down to the pill's middle, then across to its edge.
  connector: {
    position: "absolute",
    left: THREAD_GLYPH / 2 - CONNECTOR / 2,
    top: ROW_PAD + MARK_TOP + THREAD_GLYPH + 5,
    bottom: ROW_PAD + PILL_HEIGHT / 2 - CONNECTOR / 2,
    width: THREAD_GLYPH / 2 + WORDS_GAP - 5,
    borderLeftWidth: CONNECTOR,
    borderBottomWidth: CONNECTOR,
    borderBottomLeftRadius: 7,
  },
  words: { flex: 1, minWidth: 0 },
  assignee: { alignSelf: "center", justifyContent: "center", alignItems: "center" },
  head: { flexDirection: "row", alignItems: "center", gap: 12 },
  name: { flex: 1, fontSize: 17, lineHeight: NAME_LINE, fontWeight: "600", letterSpacing: -0.35 },
  age: { fontSize: 15, lineHeight: 20, fontVariant: ["tabular-nums"] },
  line: { fontSize: 15, lineHeight: 21, marginTop: 2 },
  pill: {
    flexDirection: "row",
    alignItems: "center",
    alignSelf: "flex-start",
    gap: 6,
    height: PILL_HEIGHT,
    borderRadius: PILL_HEIGHT / 2,
    paddingLeft: 10,
    paddingRight: 12,
    marginTop: 9,
  },
  pillWords: { fontSize: 14, lineHeight: 18 },
});
