import { FlashList } from "@shopify/flash-list";
import { useLayoutEffect, useState } from "react";
import { Alert, Platform, Pressable, RefreshControl, StyleSheet, View } from "react-native";
import type { Note } from "@/api";
import { ConnectionPill } from "@/features/connection/ConnectionPill";
import { emberName } from "@/features/ember/name";
import { useEmberTint } from "@/features/ember/useEmberTint";
import { inBackground } from "@/log";
import { headerItems } from "@/navigation/headerButtons";
import type { RootScreenProps } from "@/navigation/types";
import { diaryStore } from "@/services";
import { useDiary } from "@/state/hooks";
import { useOpenSecondState, useNotes } from "@/state/queries";
import { useTheme } from "@/theme";
import { ActionSheet, Button, EmptyState, Face, Icon, Loading, Text, usePullRefresh } from "@/ui";
import { isRightToLeft } from "@/ui/markdownParse";
import { days, isAssistants, isUnsent, refusal } from "./book";
import { isOlderServer } from "./store";
import { dayTitle, emptyText, noteTime, olderServerText, refusedMark, spokenNote } from "./words";

/** Asks before a note goes for good, then deletes it. */
export function confirmDelete(uid: string): void {
  Alert.alert("Delete this note?", "It goes from your diary on every device.", [
    { text: "Cancel", style: "cancel" },
    { text: "Delete", style: "destructive", onPress: () => diaryStore.getState().remove(uid) },
  ]);
}

export interface DiaryGroup {
  key: string;
  title: string;
  data: Note[];
}

export type DiaryListItem =
  | { kind: "header"; dayKey: string; title: string }
  | { kind: "entry"; note: Note; first: boolean }
  | { kind: "note"; note: Note; first: boolean; last: boolean };

/** Flattens day sections into FlashList items while preserving rounded card grouping flags. */
export function flattenDiaryGroups(groups: readonly DiaryGroup[]): DiaryListItem[] {
  if (groups.length === 0) return [];
  const items: DiaryListItem[] = [];
  for (const group of groups) {
    items.push({ kind: "header", dayKey: group.key, title: group.title });
    const ownCount = group.data.filter((n) => !isAssistants(n)).length;
    group.data.forEach((note, index) => {
      if (isAssistants(note)) {
        items.push({ kind: "entry", note, first: index === 0 });
      } else {
        items.push({ kind: "note", note, first: index === 0, last: index === ownCount - 1 });
      }
    });
  }
  return items;
}

export const diaryListItemKey = (item: DiaryListItem): string => (item.kind === "header" ? `header:${item.dayKey}` : item.note.uid);

export const getDiaryListItemType = (item: DiaryListItem): DiaryListItem["kind"] => item.kind;

/**
 * The diary: one section a day, newest on top (`Today`, `Yesterday`, `Wednesday`, `Saturday 25 October`), your notes
 * with their times and a mark on those not sent yet, the assistant's entry for the day set apart with its face and
 * read-only. A note the server refused keeps its words, marked with why. A tap edits a note; a long press offers Edit
 * and Delete, which asks first. The header's pencil writes a new note; a pull reads the diary again.
 */
export function DiaryScreen({ navigation }: RootScreenProps<"Diary">) {
  const { colors, radius, spacing } = useTheme();
  const notes = useNotes();
  const pull = usePullRefresh(notes.refetch);
  const book = useDiary((s) => s.book);
  const problem = useDiary((s) => s.problem);
  const older = useDiary((s) => s.older) || isOlderServer(notes.error);
  const ember = emberName(useOpenSecondState().data);
  const [menu, setMenu] = useState<Note | null>(null);
  const now = new Date();
  const groups: DiaryGroup[] = days(book).map((d) => ({ key: d.day, title: dayTitle(d.day, now), data: d.notes }));
  const flatItems = flattenDiaryGroups(groups);

  useLayoutEffect(() => {
    const write = () => navigation.navigate("QuickNote");
    navigation.setOptions(
      nativeBarItems
        ? {
            unstable_headerRightItems: () =>
              headerItems([{ id: "new-note", symbol: "square.and.pencil", label: "New note", onPress: write }], colors.text),
          }
        : {
            headerRight: () => (
              <Pressable onPress={write} accessibilityRole="button" accessibilityLabel="New note" hitSlop={8}>
                <Icon name="create-outline" size={24} color={colors.text} />
              </Pressable>
            ),
          },
    );
  }, [navigation, colors.text]);

  if (groups.length === 0 && notes.isLoading) return <Loading label="Reading your diary…" />;

  const banner = (
    <View style={{ gap: spacing.xs }}>
      <ConnectionPill onRetry={() => inBackground(notes.refetch(), "DiaryScreen: refetch")} />
      {problem !== null ? (
        <Pressable
          onPress={() => diaryStore.getState().dismissProblem()}
          accessibilityRole="button"
          accessibilityHint="Hides this"
          style={[styles.banner, { gap: spacing.sm, padding: spacing.md, borderRadius: radius.md, backgroundColor: colors.surface }]}
        >
          <Icon name="warning-outline" size={18} color={colors.danger} />
          <Text variant="footnote" tone="danger" style={styles.fill} accessibilityLiveRegion="polite">
            {problem}
          </Text>
          <Icon name="close" size={16} color={colors.textTertiary} />
        </Pressable>
      ) : older ? (
        <Text variant="footnote" tone="secondary" style={{ paddingHorizontal: spacing.xs }}>
          {olderServerText}
        </Text>
      ) : null}
    </View>
  );

  return (
    <>
      <FlashList<DiaryListItem>
        data={flatItems}
        extraData={{ book, ember }}
        contentInsetAdjustmentBehavior="automatic"
        contentContainerStyle={{ padding: spacing.lg, paddingBottom: spacing.xxl, ...(flatItems.length === 0 ? { flexGrow: 1 } : {}) }}
        keyExtractor={diaryListItemKey}
        getItemType={getDiaryListItemType}
        refreshControl={<RefreshControl refreshing={pull.refreshing} onRefresh={pull.onRefresh} tintColor={colors.accent} />}
        ListHeaderComponent={banner ?? undefined}
        ListEmptyComponent={
          <EmptyState
            icon="create-outline"
            title="No notes yet"
            message={emptyText(ember)}
            action={<Button label="New note" icon="create-outline" onPress={() => navigation.navigate("QuickNote")} />}
          />
        }
        renderItem={({ item }) => {
          if (item.kind === "header") {
            return (
              <Text
                variant="headline"
                weight="600"
                accessibilityRole="header"
                style={{ paddingHorizontal: spacing.xs, paddingTop: spacing.lg, paddingBottom: spacing.sm }}
              >
                {item.title}
              </Text>
            );
          }
          if (item.kind === "entry") {
            return <Entry note={item.note} ember={ember} first={item.first} />;
          }
          // Your notes as one rounded group, a hairline between them; the assistant's entry, last, stands apart.
          return (
            <View
              style={{
                backgroundColor: colors.surface,
                overflow: "hidden",
                borderTopLeftRadius: item.first ? radius.lg : 0,
                borderTopRightRadius: item.first ? radius.lg : 0,
                borderBottomLeftRadius: item.last ? radius.lg : 0,
                borderBottomRightRadius: item.last ? radius.lg : 0,
              }}
            >
              {item.first ? null : (
                <View style={{ height: StyleSheet.hairlineWidth, backgroundColor: colors.border, marginLeft: spacing.lg }} />
              )}
              <NoteRow
                note={item.note}
                unsent={isUnsent(book, item.note.uid)}
                refused={refusal(book, item.note.uid)}
                onPress={() => navigation.navigate("QuickNote", { uid: item.note.uid })}
                onLongPress={() => setMenu(item.note)}
              />
            </View>
          );
        }}
      />
      <ActionSheet
        visible={menu !== null}
        title={menu ? `${noteTime(menu)} · ${menu.text}` : undefined}
        actions={
          menu
            ? [
                { label: "Edit", icon: "create-outline", onPress: () => navigation.navigate("QuickNote", { uid: menu.uid }) },
                { label: "Delete", icon: "trash-outline", destructive: true, onPress: () => confirmDelete(menu.uid) },
              ]
            : []
        }
        onClose={() => setMenu(null)}
      />
    </>
  );
}

/** A note of yours: its time, its words, a mark while it isn't sent or after the server refused it (with why). */
function NoteRow({
  note,
  unsent,
  refused,
  onPress,
  onLongPress,
}: {
  note: Note;
  unsent: boolean;
  refused: string | null;
  onPress: () => void;
  onLongPress: () => void;
}) {
  const { colors, spacing } = useTheme();
  return (
    <Pressable
      onPress={onPress}
      onLongPress={onLongPress}
      accessibilityRole="button"
      accessibilityLabel={spokenNote(note, unsent, refused)}
      accessibilityHint="Opens it to edit; long press to delete it"
      accessibilityActions={[{ name: "delete", label: "Delete" }]}
      onAccessibilityAction={(event) => event.nativeEvent.actionName === "delete" && confirmDelete(note.uid)}
      style={({ pressed }) => [
        styles.row,
        {
          gap: spacing.md,
          paddingHorizontal: spacing.lg,
          paddingVertical: spacing.md,
          backgroundColor: pressed ? colors.surfaceRaised : colors.surface,
        },
      ]}
    >
      <Text variant="footnote" tone="secondary" style={[styles.time, { paddingTop: 2 }]}>
        {noteTime(note)}
      </Text>
      <View style={[styles.fill, { gap: spacing.xs }]}>
        <Text style={isRightToLeft(note.text) ? styles.rtl : undefined}>{note.text}</Text>
        {refused ? (
          <Text variant="footnote" tone="danger">
            {refusedMark(refused)}
          </Text>
        ) : null}
      </View>
      {unsent ? <Icon name="cloud-offline-outline" size={16} color={colors.textSecondary} /> : null}
      {refused ? <Icon name="warning-outline" size={16} color={colors.danger} /> : null}
    </Pressable>
  );
}

/** The assistant's entry for the day: its face and name, set apart from your notes, and read-only. */
function Entry({ note, ember, first }: { note: Note; ember: string; first: boolean }) {
  const { colors, radius, spacing } = useTheme();
  const tint = useEmberTint();
  return (
    <View
      accessible
      accessibilityLabel={`${ember} on the day: ${note.text}`}
      style={{
        gap: spacing.sm,
        marginTop: first ? 0 : spacing.sm,
        padding: spacing.md,
        borderRadius: radius.lg,
        backgroundColor: colors.accentSoft,
      }}
    >
      <View style={[styles.row, styles.center, { gap: spacing.sm }]}>
        <Face size={22} tint={tint} />
        <Text variant="callout" weight="600">
          {ember}
        </Text>
        <Text variant="callout" tone="secondary">
          on the day
        </Text>
      </View>
      <Text variant="callout" selectable style={isRightToLeft(note.text) ? styles.rtl : undefined}>
        {note.text}
      </Text>
    </View>
  );
}

const ios = Platform.OS === "ios";
/** UIKit's own bar button items, as the chat's header has them, are iOS 26's (headerButtons.ts). */
const nativeBarItems = ios && Number.parseInt(String(Platform.Version), 10) >= 26;

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "flex-start" },
  center: { alignItems: "center" },
  fill: { flex: 1 },
  time: { width: 64, fontVariant: ["tabular-nums"] },
  rtl: { writingDirection: "rtl", textAlign: "right" },
  banner: { flexDirection: "row", alignItems: "center" },
});
