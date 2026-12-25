import { FlashList } from "@shopify/flash-list";
import { useState } from "react";
import { Modal, Pressable, ScrollView, StyleSheet, View, useWindowDimensions } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import type { TaskArtifact } from "@/api";
import { Video } from "@/features/files/FileScreen";
import { ServerImage } from "@/features/files/ServerImage";
import { useTheme } from "@/theme";
import { Icon, LeftEdgeSwipeBack, Text } from "@/ui";
import { groupResultRounds, humanizeFileName, roundCount, roundState, shownRound, type ResultRound } from "./resultRounds";
import { mediaKind } from "./threadState";

const isVideo = (a: TaskArtifact) => mediaKind(a) === "video";
/** Classifies viewer slides into video vs image recycling pools. */
export const getMediaViewerItemType = (artifact: TaskArtifact): "video" | "image" => (isVideo(artifact) ? "video" : "image");
/** What it shows: its caption, else its file name made readable. */
const label = (a: TaskArtifact) => a.caption?.trim() || humanizeFileName(a.name);

/** A picture, or a video's poster with a play badge (a dark frame when it has none). */
function Still({ item, width, height, radius }: { item: TaskArtifact; width: number | "100%"; height: number; radius: number }) {
  const video = isVideo(item);
  const still = video ? item.thumb : (item.thumb ?? item.url);
  return (
    <View style={{ width, height, borderRadius: radius, overflow: "hidden", backgroundColor: "#000000" }}>
      {still ? <ServerImage path={still} style={StyleSheet.absoluteFill} resizeMode={video ? "cover" : "contain"} /> : null}
      {video ? (
        <View testID="thread-media-play" style={[StyleSheet.absoluteFill, styles.center]}>
          <View style={[styles.badge, { width: height > 80 ? 52 : 26, height: height > 80 ? 52 : 26 }]}>
            <Icon name="play" size={height > 80 ? 24 : 13} color="#FFFFFF" />
          </View>
        </View>
      ) : null}
    </View>
  );
}

/**
 * A task's pictures and videos as a gallery: one featured (tap it for fullscreen), a filmstrip to switch, and a fullscreen
 * viewer to swipe through them all, where a video plays. They come in rounds, each batch the work gave: the latest is
 * shown, 01 → N, and an earlier one is a tap away on the round switcher.
 */
export function MediaGallery({ items }: { items: readonly TaskArtifact[] }) {
  const [index, setIndex] = useState(0);
  const [open, setOpen] = useState(false);
  const [picked, setPicked] = useState<number | null>(null);
  const [choosing, setChoosing] = useState(false);
  const rounds = groupResultRounds(items);
  const round = shownRound(rounds, picked);
  return (
    <MediaGalleryView
      items={round ? round.frames.map((f) => f.art) : items}
      index={index}
      open={open}
      onIndex={setIndex}
      onOpen={() => setOpen(true)}
      onClose={() => setOpen(false)}
      rounds={rounds}
      round={round?.n ?? null}
      choosing={choosing}
      onChoosing={setChoosing}
      onRound={(n) => {
        // The latest stays the latest: a newer round, when it comes, is the one shown.
        setPicked(rounds.find((r) => r.n === n)?.latest ? null : n);
        setIndex(0);
        setChoosing(false);
      }}
    />
  );
}

/**
 * The quiet round switcher, only with two rounds or more: "Round 2 (Latest)", tap for the list of rounds, older ones
 * marked superseded; on an older round, a calm line saying so and the way back to the latest.
 */
export function RoundSwitcher({
  rounds,
  round,
  choosing,
  onChoosing,
  onRound,
}: {
  rounds: readonly ResultRound[];
  round: number;
  choosing: boolean;
  onChoosing: (open: boolean) => void;
  onRound: (n: number) => void;
}) {
  const { colors, radius, spacing } = useTheme();
  const shown = rounds.find((r) => r.n === round);
  const latest = rounds[rounds.length - 1];
  if (rounds.length < 2 || !shown || !latest) return null;
  return (
    <View testID="thread-media-rounds" style={{ gap: spacing.xs }}>
      <Pressable
        testID="thread-media-round-switch"
        onPress={() => onChoosing(!choosing)}
        accessibilityRole="button"
        accessibilityLabel={`Round ${shown.n}, ${roundState(shown).toLowerCase()}. Choose a round`}
        accessibilityState={{ expanded: choosing }}
        hitSlop={6}
        style={[styles.row, { gap: 4, alignSelf: "flex-start" }]}
      >
        <Text variant="footnote" weight="600" tone="secondary">
          {`Round ${shown.n} (${roundState(shown)})`}
        </Text>
        <Icon name={choosing ? "chevron-up" : "chevron-down"} size={12} color={colors.textTertiary} />
      </Pressable>
      {choosing ? (
        <View
          testID="thread-media-round-list"
          style={{ borderRadius: radius.md, borderWidth: 1, borderColor: colors.borderDefault, overflow: "hidden" }}
        >
          {[...rounds].reverse().map((r) => (
            <Pressable
              key={r.n}
              testID={`thread-media-round-${r.n}`}
              onPress={() => onRound(r.n)}
              accessibilityRole="button"
              accessibilityLabel={`Show round ${r.n}, ${roundState(r).toLowerCase()}`}
              accessibilityState={{ selected: r.n === shown.n }}
              style={[
                styles.row,
                {
                  gap: spacing.sm,
                  paddingHorizontal: spacing.md,
                  paddingVertical: spacing.sm,
                  backgroundColor: r.n === shown.n ? colors.surfaceL1 : "transparent",
                },
              ]}
            >
              <View style={styles.flex}>
                <Text variant="footnote" weight={r.n === shown.n ? "600" : undefined} numberOfLines={1}>
                  {r.label ? `Round ${r.n} · ${r.label}` : `Round ${r.n}`}
                </Text>
                <Text variant="caption" tone="tertiary">
                  {`${roundState(r)} · ${roundCount(r)}`}
                </Text>
              </View>
              {r.n === shown.n ? <Icon name="checkmark" size={14} color={colors.textSecondary} /> : null}
            </Pressable>
          ))}
        </View>
      ) : null}
      {shown.latest ? null : (
        <View testID="thread-media-superseded" style={[styles.row, { gap: spacing.sm }]}>
          <Text variant="footnote" tone="tertiary" style={styles.flex}>
            {`Viewing superseded Round ${shown.n}`}
          </Text>
          <Pressable
            testID="thread-media-back-to-latest"
            onPress={() => onRound(latest.n)}
            accessibilityRole="button"
            accessibilityLabel="Back to latest"
            hitSlop={6}
          >
            <Text variant="footnote" tone="accent" weight="600">
              Back to latest
            </Text>
          </Pressable>
        </View>
      )}
    </View>
  );
}

/** The gallery as drawn for an index, and whether the fullscreen viewer is open. */
export function MediaGalleryView({
  items,
  index,
  open,
  onIndex,
  onOpen,
  onClose,
  rounds = [],
  round = null,
  choosing = false,
  onChoosing = () => undefined,
  onRound = () => undefined,
}: {
  items: readonly TaskArtifact[];
  index: number;
  open: boolean;
  onIndex: (i: number) => void;
  onOpen: () => void;
  onClose: () => void;
  /** Every round, oldest first; the switcher shows with two or more. */
  rounds?: readonly ResultRound[];
  /** The round shown (its `n`). */
  round?: number | null;
  choosing?: boolean;
  onChoosing?: (open: boolean) => void;
  onRound?: (n: number) => void;
}) {
  const { colors, radius, spacing } = useTheme();
  if (items.length === 0) return null;
  const at = Math.min(index, items.length - 1);
  const item = items[at]!;
  const videos = items.filter(isVideo).length;
  const count = [
    items.length - videos ? `${items.length - videos} ${items.length - videos === 1 ? "image" : "images"}` : "",
    videos ? `${videos} ${videos === 1 ? "video" : "videos"}` : "",
  ]
    .filter(Boolean)
    .join(" · ");
  return (
    <View testID="thread-media-gallery" style={{ gap: spacing.sm }}>
      <View style={styles.row}>
        <Text variant="footnote" weight="600" tone="secondary" style={styles.flex}>
          Media
        </Text>
        <Text variant="footnote" tone="tertiary">
          {count}
        </Text>
      </View>
      {round != null ? <RoundSwitcher rounds={rounds} round={round} choosing={choosing} onChoosing={onChoosing} onRound={onRound} /> : null}
      <Pressable
        testID="thread-media-stage"
        onPress={onOpen}
        accessibilityRole="button"
        accessibilityLabel={`${isVideo(item) ? "Play" : "Open"} ${label(item)} fullscreen`}
      >
        <Still item={item} width="100%" height={220} radius={radius.lg} />
      </Pressable>
      <View style={[styles.row, { gap: spacing.sm }]}>
        <View style={styles.flex}>
          <Text testID="thread-media-title" variant="callout" weight="600" numberOfLines={1}>
            {label(item)}
          </Text>
          {item.caption?.trim() || label(item) === item.name ? null : (
            <Text testID="thread-media-file" variant="caption" tone="tertiary" numberOfLines={1}>
              {item.name}
            </Text>
          )}
        </View>
        <Text testID="thread-media-counter" variant="footnote" tone="tertiary">
          {`${at + 1} / ${items.length}`}
        </Text>
      </View>
      {items.length > 1 ? (
        <ScrollView
          testID="thread-media-filmstrip"
          horizontal
          showsHorizontalScrollIndicator={false}
          contentContainerStyle={{ gap: spacing.sm }}
        >
          {items.map((a, i) => (
            <Pressable
              key={a.id}
              testID={`thread-media-thumb-${a.id}`}
              onPress={() => onIndex(i)}
              accessibilityRole="button"
              accessibilityLabel={`Show ${label(a)}`}
              accessibilityState={{ selected: i === at }}
              style={{ borderRadius: radius.md, borderWidth: 2, borderColor: i === at ? colors.focal : "transparent" }}
            >
              <Still item={a} width={84} height={56} radius={radius.sm} />
            </Pressable>
          ))}
        </ScrollView>
      ) : null}
      {open ? <MediaViewer items={items} index={at} onIndex={onIndex} onClose={onClose} /> : null}
    </View>
  );
}

/** Fullscreen: swipe between the pictures and videos; the one in view plays when it's a video. */
export function MediaViewer({
  items,
  index,
  onIndex,
  onClose,
}: {
  items: readonly TaskArtifact[];
  index: number;
  onIndex: (i: number) => void;
  onClose: () => void;
}) {
  const { width, height } = useWindowDimensions();
  const insets = useSafeAreaInsets();
  const item = items[index]!;
  return (
    <Modal
      visible
      transparent
      animationType="fade"
      onRequestClose={onClose}
      supportedOrientations={["portrait", "landscape"]}
      statusBarTranslucent
      navigationBarTranslucent
    >
      <LeftEdgeSwipeBack enabled onBack={onClose} scrim>
        <View testID="thread-media-viewer" style={[styles.viewer, { paddingTop: insets.top }]}>
          <View style={[styles.row, styles.viewerBar]}>
            <Text variant="callout" weight="600" numberOfLines={1} style={[styles.flex, { color: "#FFFFFF" }]}>
              {label(item)}
            </Text>
            <Text variant="footnote" style={{ color: "#FFFFFFB3" }}>
              {`${index + 1} / ${items.length}`}
            </Text>
            <Pressable onPress={onClose} accessibilityRole="button" accessibilityLabel="Close" hitSlop={10}>
              <Icon name="close" size={26} color="#FFFFFF" />
            </Pressable>
          </View>
          <FlashList<TaskArtifact>
            data={items as TaskArtifact[]}
            keyExtractor={(a) => String(a.id)}
            getItemType={getMediaViewerItemType}
            extraData={{ index, width, height, top: insets.top }}
            horizontal
            pagingEnabled
            showsHorizontalScrollIndicator={false}
            initialScrollIndex={index}
            maintainVisibleContentPosition={{ disabled: true }}
            onMomentumScrollEnd={(e) => onIndex(Math.round(e.nativeEvent.contentOffset.x / Math.max(1, width)))}
            renderItem={({ item: a, index: i }) => (
              <View style={{ width, height: height - insets.top - 64 }}>
                {isVideo(a) && i === index ? (
                  <Video path={a.url} />
                ) : isVideo(a) ? (
                  <Still item={a} width={width} height={height - insets.top - 64} radius={0} />
                ) : (
                  <ServerImage path={a.url} style={styles.fill} resizeMode="contain" accessibilityLabel={label(a)} />
                )}
              </View>
            )}
          />
        </View>
      </LeftEdgeSwipeBack>
    </Modal>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center" },
  flex: { flex: 1 },
  fill: { flex: 1 },
  center: { alignItems: "center", justifyContent: "center" },
  badge: { borderRadius: 999, backgroundColor: "#000000B3", alignItems: "center", justifyContent: "center" },
  viewer: { flex: 1, backgroundColor: "#000000" },
  viewerBar: { gap: 12, paddingHorizontal: 16, height: 64 },
});
