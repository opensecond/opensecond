import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import * as RN from "react-native";
import { computeSliceLayout } from "@opensecond/client-sync/chatMotions";
import { ServerImage } from "@/features/files/ServerImage";
import { CHAT_THUMB_WIDTH_GRID, CHAT_THUMB_WIDTH_SINGLE } from "@/features/files/serverImageLoader";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import type { ShownFile } from "./Attachments";

const MAX_VISIBLE_SLICES = 6;
const SLICE_ROW_HEIGHT = 156;
const LIGHTBOX_BACKDROP = "#000000";

export interface PhotoSlicesProps {
  /** Image attachments to render as an expandable horizontal slice strip (2+ photos). */
  files: readonly ShownFile[];
  /** Horizontal alignment matching the owning bubble. */
  align?: "left" | "right";
}

function triggerLightHaptic(): void {
  void import("expo-haptics").then((Haptics) => Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Light)).catch(() => undefined);
}

function configureSliceAnimation(reducedMotion: boolean): void {
  if (reducedMotion) return;
  const layoutAnim = RN.LayoutAnimation;
  if (typeof layoutAnim?.configureNext === "function" && layoutAnim.Presets?.easeInEaseOut) {
    layoutAnim.configureNext(layoutAnim.Presets.easeInEaseOut);
  }
}

/**
 * Side-by-side expandable photo slices for multi-image messages (`2+` pictures).
 * First tap expands a slice smoothly; tapping the active slice opens a full-screen swipeable lightbox.
 */
export function PhotoSlices({ files, align = "left" }: PhotoSlicesProps) {
  const { radius, spacing } = useTheme();
  const [activeIndex, setActiveIndex] = useState<number>(0);
  const [lightboxIndex, setLightboxIndex] = useState<number | null>(null);
  const reducedMotionRef = useRef(false);

  useEffect(() => {
    let active = true;
    const info = RN.AccessibilityInfo;
    if (typeof info?.isReduceMotionEnabled !== "function") return undefined;
    void info
      .isReduceMotionEnabled()
      .then((enabled) => {
        if (active) reducedMotionRef.current = Boolean(enabled);
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, []);

  const layout = useMemo(() => computeSliceLayout(files.length, activeIndex, MAX_VISIBLE_SLICES), [files.length, activeIndex]);
  const visibleFiles = useMemo(() => files.slice(0, layout.visibleCount), [files, layout.visibleCount]);
  const safeActiveIndex = Math.min(Math.max(0, activeIndex), Math.max(0, visibleFiles.length - 1));

  const handleSlicePress = useCallback(
    (index: number) => {
      if (index === safeActiveIndex) {
        setLightboxIndex(index);
        return;
      }
      configureSliceAnimation(reducedMotionRef.current);
      triggerLightHaptic();
      setActiveIndex(index);
    },
    [safeActiveIndex],
  );

  const handleCloseLightbox = useCallback(() => {
    setLightboxIndex(null);
  }, []);

  if (files.length === 0) return null;

  return (
    <RN.View
      testID="mobile-photo-slices"
      style={[
        styles.row,
        {
          gap: spacing.xs,
          alignSelf: align === "right" ? "flex-end" : "flex-start",
        },
      ]}
    >
      {visibleFiles.map((file, index) => {
        const isActive = index === safeActiveIndex;
        const isOverflowTile = index === layout.visibleCount - 1 && layout.overflowCount > 0;
        const weight = layout.weights[index] ?? 1;
        return (
          <RN.Pressable
            key={`${file.url}-${index}`}
            testID={`mobile-photo-slice-${index}`}
            onPress={() => handleSlicePress(index)}
            accessibilityRole="imagebutton"
            accessibilityState={{ expanded: isActive }}
            accessibilityLabel={
              isOverflowTile
                ? `Picture ${file.name}, plus ${layout.overflowCount} more`
                : isActive
                  ? `Picture ${file.name}, tap to open full screen`
                  : `Picture ${file.name}, tap to expand`
            }
            style={[
              styles.slice,
              {
                flex: weight,
                borderRadius: radius.md,
              },
            ]}
          >
            <SliceImage file={file} borderRadius={radius.md} />
            {isOverflowTile ? (
              <RN.View testID="mobile-photo-slices-overflow" pointerEvents="none" style={[styles.overflow, { borderRadius: radius.md }]}>
                <Text variant="headline" weight="700" style={styles.overflowText}>
                  {`+${layout.overflowCount}`}
                </Text>
              </RN.View>
            ) : null}
          </RN.Pressable>
        );
      })}
      {lightboxIndex !== null ? (
        <PhotoSlicesLightbox files={files} initialIndex={lightboxIndex} onChangeIndex={setLightboxIndex} onClose={handleCloseLightbox} />
      ) : null}
    </RN.View>
  );
}

function SliceImage({ file, borderRadius }: { file: ShownFile; borderRadius: number }) {
  const { colors } = useTheme();
  const [loaded, setLoaded] = useState(false);
  const handleImageSize = useCallback(() => {
    setLoaded(true);
  }, []);

  return (
    <RN.View style={styles.sliceInner}>
      <ServerImage
        path={file.url}
        thumbWidth={CHAT_THUMB_WIDTH_GRID}
        width={file.width}
        height={file.height}
        thumbhash={file.thumbhash}
        onImageSize={handleImageSize}
        style={{ width: "100%", height: "100%", borderRadius }}
      />
      {!loaded ? (
        <RN.View
          testID="mobile-image-crossfade-veil"
          pointerEvents="none"
          style={[styles.veil, { backgroundColor: colors.surfaceRaised, borderRadius }]}
        />
      ) : null}
    </RN.View>
  );
}

interface PhotoSlicesLightboxProps {
  files: readonly ShownFile[];
  initialIndex: number;
  onChangeIndex: (index: number) => void;
  onClose: () => void;
}

function PhotoSlicesLightbox({ files, initialIndex, onChangeIndex, onClose }: PhotoSlicesLightboxProps) {
  const { spacing } = useTheme();
  const ModalComponent = RN.Modal;
  const ScrollViewComponent = RN.ScrollView;
  const pagerRef = useRef<{ scrollTo: (opts: { x: number; animated?: boolean }) => void } | null>(null);
  const initialWidth = RN.Dimensions?.get?.("window")?.width ?? 390;
  const [pageWidth, setPageWidth] = useState(initialWidth > 0 ? initialWidth : 390);
  const safeIndex = Math.min(Math.max(0, initialIndex), Math.max(0, files.length - 1));
  const current = files[safeIndex]!;
  const isIos = RN.Platform?.OS === "ios";
  const topInset = isIos ? 54 : 24;
  const bottomInset = isIos ? 34 : 20;

  const goToIndex = useCallback(
    (next: number) => {
      const clamped = Math.min(Math.max(0, next), Math.max(0, files.length - 1));
      onChangeIndex(clamped);
      pagerRef.current?.scrollTo({ x: clamped * pageWidth, animated: true });
    },
    [files.length, onChangeIndex, pageWidth],
  );

  const handleLayout = useCallback(
    (event: { nativeEvent: { layout: { width: number } } }) => {
      const measured = event.nativeEvent.layout.width;
      if (measured > 0 && measured !== pageWidth) {
        setPageWidth(measured);
        pagerRef.current?.scrollTo({ x: safeIndex * measured, animated: false });
      }
    },
    [pageWidth, safeIndex],
  );

  const handleMomentumScrollEnd = useCallback(
    (event: { nativeEvent: { contentOffset: { x: number } } }) => {
      if (pageWidth <= 0) return;
      const offsetX = event.nativeEvent.contentOffset.x;
      const next = Math.min(Math.max(0, Math.round(offsetX / pageWidth)), Math.max(0, files.length - 1));
      if (next !== safeIndex) onChangeIndex(next);
    },
    [files.length, onChangeIndex, pageWidth, safeIndex],
  );

  if (!ModalComponent || !ScrollViewComponent) return null;

  return (
    <ModalComponent
      visible
      animationType="fade"
      presentationStyle="fullScreen"
      statusBarTranslucent
      navigationBarTranslucent
      onRequestClose={onClose}
      supportedOrientations={["portrait", "landscape"]}
    >
      <RN.View testID="mobile-photo-slices-lightbox" style={styles.lightboxRoot}>
        <RN.View
          style={[
            styles.topBar,
            {
              paddingTop: topInset,
              paddingHorizontal: spacing.lg,
              paddingBottom: spacing.sm,
              gap: spacing.md,
            },
          ]}
        >
          <RN.View style={styles.titleBlock}>
            <Text variant="headline" numberOfLines={1} ellipsizeMode="middle" style={styles.whiteText}>
              {current.name}
            </Text>
            <Text testID="mobile-photo-slices-counter" variant="caption" style={styles.mutedText}>
              {`${safeIndex + 1} / ${files.length}`}
            </Text>
          </RN.View>
          <RN.Pressable
            testID="mobile-photo-slices-close"
            onPress={onClose}
            accessibilityRole="button"
            accessibilityLabel="Close photo viewer"
            hitSlop={12}
            style={({ pressed }) => [styles.iconButton, pressed && styles.pressed]}
          >
            <Icon name="close" size={20} color="#FFFFFF" />
          </RN.Pressable>
        </RN.View>

        <RN.View style={styles.stage} onLayout={handleLayout}>
          <ScrollViewComponent
            ref={pagerRef as never}
            horizontal
            pagingEnabled
            showsHorizontalScrollIndicator={false}
            contentOffset={{ x: safeIndex * pageWidth, y: 0 }}
            onMomentumScrollEnd={handleMomentumScrollEnd}
            style={styles.stage}
          >
            {files.map((file, idx) => (
              <RN.View key={`${file.url}-page-${idx}`} style={[styles.page, { width: pageWidth }]}>
                <ServerImage
                  path={file.url}
                  thumbWidth={CHAT_THUMB_WIDTH_SINGLE}
                  width={file.width}
                  height={file.height}
                  thumbhash={file.thumbhash}
                  resizeMode="contain"
                  accessibilityLabel={file.name}
                  style={styles.lightboxImage}
                />
              </RN.View>
            ))}
          </ScrollViewComponent>
        </RN.View>

        <RN.View
          style={[
            styles.bottomBar,
            {
              paddingTop: spacing.sm,
              paddingBottom: bottomInset,
              paddingHorizontal: spacing.lg,
              gap: spacing.md,
            },
          ]}
        >
          <RN.Pressable
            testID="mobile-photo-slices-prev"
            disabled={safeIndex <= 0}
            onPress={() => goToIndex(safeIndex - 1)}
            accessibilityRole="button"
            accessibilityLabel="Previous photo"
            hitSlop={8}
            style={({ pressed }) => [styles.navButton, safeIndex <= 0 && styles.disabled, pressed && styles.pressed]}
          >
            <Icon name="chevron-back" size={20} color="#FFFFFF" />
            <Text variant="callout" weight="600" style={styles.whiteText}>
              Prev
            </Text>
          </RN.Pressable>

          <Text variant="footnote" style={styles.mutedText}>
            {`${safeIndex + 1} / ${files.length}`}
          </Text>

          <RN.Pressable
            testID="mobile-photo-slices-next"
            disabled={safeIndex >= files.length - 1}
            onPress={() => goToIndex(safeIndex + 1)}
            accessibilityRole="button"
            accessibilityLabel="Next photo"
            hitSlop={8}
            style={({ pressed }) => [styles.navButton, safeIndex >= files.length - 1 && styles.disabled, pressed && styles.pressed]}
          >
            <Text variant="callout" weight="600" style={styles.whiteText}>
              Next
            </Text>
            <Icon name="chevron-forward" size={20} color="#FFFFFF" />
          </RN.Pressable>
        </RN.View>
      </RN.View>
    </ModalComponent>
  );
}

const styles = RN.StyleSheet.create({
  row: {
    flexDirection: "row",
    alignItems: "stretch",
    width: "100%",
    maxWidth: 320,
    height: SLICE_ROW_HEIGHT,
  },
  slice: {
    overflow: "hidden",
    minWidth: 0,
    height: "100%",
  },
  sliceInner: {
    width: "100%",
    height: "100%",
    position: "relative",
  },
  veil: {
    position: "absolute",
    top: 0,
    right: 0,
    bottom: 0,
    left: 0,
    opacity: 0.22,
  },
  overflow: {
    position: "absolute",
    top: 0,
    right: 0,
    bottom: 0,
    left: 0,
    backgroundColor: "rgba(0, 0, 0, 0.54)",
    alignItems: "center",
    justifyContent: "center",
  },
  overflowText: {
    color: "#FFFFFF",
  },
  lightboxRoot: {
    flex: 1,
    backgroundColor: LIGHTBOX_BACKDROP,
  },
  topBar: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
  },
  titleBlock: {
    flex: 1,
    minWidth: 0,
    gap: 2,
  },
  whiteText: {
    color: "#FFFFFF",
  },
  mutedText: {
    color: "rgba(255, 255, 255, 0.72)",
  },
  iconButton: {
    width: 36,
    height: 36,
    borderRadius: 18,
    backgroundColor: "rgba(255, 255, 255, 0.14)",
    alignItems: "center",
    justifyContent: "center",
  },
  stage: {
    flex: 1,
    minHeight: 0,
  },
  page: {
    height: "100%",
    alignItems: "center",
    justifyContent: "center",
    paddingHorizontal: 12,
  },
  lightboxImage: {
    width: "100%",
    height: "100%",
  },
  bottomBar: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
  },
  navButton: {
    flexDirection: "row",
    alignItems: "center",
    gap: 4,
    paddingHorizontal: 12,
    paddingVertical: 8,
    borderRadius: 999,
    backgroundColor: "rgba(255, 255, 255, 0.14)",
  },
  disabled: {
    opacity: 0.35,
  },
  pressed: {
    opacity: 0.7,
  },
});
