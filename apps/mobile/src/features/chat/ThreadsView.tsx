import { useMemo, useState } from "react";
import { Modal, Pressable, ScrollView, SectionList, StyleSheet, TextInput, View } from "react-native";
import Animated, { SlideInRight, useReducedMotion } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { minTap, useTheme } from "@/theme";
import { FloatingTopBar, GlassCircle, Icon, Text, floatingTopInset } from "@/ui";
import { ContextPanel, type ContextPanelProps } from "./ContextPanel";
import {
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
  /** What the search starts with, open (for previews and tests). */
  initialQuery?: string;
  now?: Date;
}

/**
 * The room's threads on a page of their own, over the chat: a glass back circle and a search circle, the title (a tap
 * switches it to the room's Context and back), then the threads in folding sections. It starts afresh each time it opens.
 */
export function ThreadsView({ visible, onClose, ...page }: ThreadsViewProps) {
  return (
    <Modal visible={visible} transparent animationType="fade" onRequestClose={onClose} statusBarTranslucent navigationBarTranslucent>
      <ThreadsPage onClose={onClose} {...page} />
    </Modal>
  );
}

function ThreadsPage({
  onClose,
  threads,
  onOpenThread,
  initialTab = "threads",
  initialQuery,
  now = new Date(),
  ...context
}: Omit<ThreadsViewProps, "visible">) {
  const { colors, spacing } = useTheme();
  const insets = useSafeAreaInsets();
  const reduced = useReducedMotion();
  const [tab, setTab] = useState<ThreadsContextTab>(threads === null ? "context" : initialTab);
  // null: the search is closed.
  const [query, setQuery] = useState<string | null>(initialQuery ?? null);
  const [toggled, setToggled] = useState<ReadonlySet<ThreadGroup>>(() => new Set());
  const searching = query !== null && query.trim() !== "";
  const sections = useMemo(() => threadSections(searchThreads(threads ?? [], query ?? "")), [threads, query]);
  const listing = tab === "threads";
  // A search opens every section, so no match hides in a folded one.
  const isOpen = (s: ThreadSection) => searching || s.collapsed === toggled.has(s.key);
  const toggle = (key: ThreadGroup) =>
    setToggled((cur) => {
      const next = new Set(cur);
      if (!next.delete(key)) next.add(key);
      return next;
    });
  const content = { paddingTop: floatingTopInset(insets.top) + 6, paddingBottom: insets.bottom + 32, paddingHorizontal: spacing.xl };
  const title = (
    <PageTitle
      label={TAB_LABEL[tab]}
      onPress={
        threads === null
          ? undefined
          : () => {
              setTab(otherTab(tab));
              setQuery(null);
            }
      }
      other={TAB_LABEL[otherTab(tab)]}
    />
  );
  return (
    <Animated.View
      testID="threads-view"
      entering={reduced ? undefined : SlideInRight.duration(260)}
      accessibilityViewIsModal
      style={[styles.page, { backgroundColor: colors.background }]}
    >
      {listing ? (
        <SectionList
          testID="threads-list"
          sections={sections.map((s) => ({ ...s, data: isOpen(s) ? s.threads : [] }))}
          keyExtractor={(t) => t.id}
          stickySectionHeadersEnabled={false}
          keyboardShouldPersistTaps="handled"
          keyboardDismissMode="on-drag"
          showsVerticalScrollIndicator={false}
          contentContainerStyle={content}
          ListHeaderComponent={
            <>
              {title}
              {query !== null ? <SearchField query={query} onQuery={setQuery} /> : null}
            </>
          }
          ListEmptyComponent={
            <Text tone="secondary" style={styles.empty}>
              {searching ? `No threads match “${query.trim()}”.` : "No threads here yet. Work that gets a thread of its own shows up here."}
            </Text>
          }
          renderSectionHeader={({ section }) => (
            <SectionHeader section={section} open={isOpen(section)} onPress={searching ? undefined : () => toggle(section.key)} />
          )}
          renderItem={({ item }) => <ThreadRow thread={item} now={now} onPress={() => onOpenThread(item)} />}
        />
      ) : (
        <ScrollView testID="threads-context" showsVerticalScrollIndicator={false} contentContainerStyle={content}>
          {title}
          <View style={styles.context}>
            <ContextPanel {...context} />
          </View>
        </ScrollView>
      )}
      <FloatingTopBar
        left={<GlassCircle testID="threads-back" icon="chevron-back" label="Back to the chat" onPress={onClose} />}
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
    </Animated.View>
  );
}

/** The page's title in large type; a tap switches the page to its other side. */
function PageTitle({ label, other, onPress }: { label: string; other: string; onPress?: () => void }) {
  const { colors } = useTheme();
  return (
    <Pressable
      testID="threads-title"
      onPress={onPress}
      disabled={!onPress}
      accessibilityRole={onPress ? "button" : "header"}
      accessibilityLabel={label}
      accessibilityHint={onPress ? `Switches to ${other}` : undefined}
      hitSlop={6}
      style={({ pressed }) => [styles.title, pressed && styles.pressed]}
    >
      <Text style={[styles.titleWords, { color: colors.text }]}>{label}</Text>
      {onPress ? <Icon name="chevron-expand" size={22} color={colors.text} /> : null}
    </Pressable>
  );
}

function SearchField({ query, onQuery }: { query: string; onQuery: (query: string) => void }) {
  const { colors } = useTheme();
  return (
    <View style={[styles.search, { backgroundColor: colors.controlFill, borderColor: colors.borderDefault }]}>
      <Icon name="search-outline" size={17} color={colors.textSecondary} />
      <TextInput
        testID="threads-search-input"
        value={query}
        onChangeText={onQuery}
        autoFocus
        placeholder="Search threads"
        placeholderTextColor={colors.textTertiary}
        accessibilityLabel="Search threads"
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
 * mark by a thin line. The whole row opens its conversation.
 */
function ThreadRow({ thread, now, onPress }: { thread: ListedThread; now: Date; onPress: () => void }) {
  const { colors } = useTheme();
  const age = threadAge(thread.lastAt, now);
  const pill = thread.artifacts > 0 ? artifactLabel(thread.artifacts) : null;
  const pillGround = colors.surfaceL3;
  return (
    <Pressable
      testID={`thread-row-${thread.id}`}
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={[thread.title, thread.line, age, pill].filter(Boolean).join(", ")}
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
        <Text numberOfLines={1} style={[styles.line, { color: colors.textSecondary }]}>
          {thread.line}
        </Text>
        {pill ? (
          <View testID={`thread-artifacts-${thread.id}`} style={[styles.pill, { backgroundColor: pillGround }]}>
            <ArtifactGlyph color={colors.textSecondary} ground={pillGround} />
            <Text maxFontSizeMultiplier={1.3} style={[styles.pillWords, { color: colors.textSecondary }]}>
              {pill}
            </Text>
          </View>
        ) : null}
      </View>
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
