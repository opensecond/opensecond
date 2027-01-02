import {
  GALLERY_DETENTS,
  applyDragSelection,
  resolveGalleryDetent,
  shouldUseInAppPhotoGallery,
  type GalleryDetent,
} from "@opensecond/client-sync/scheduledAndGestures";
import { Image } from "expo-image";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ActivityIndicator, Dimensions, FlatList, Platform, Pressable, StyleSheet, View, type LayoutChangeEvent } from "react-native";
import { Gesture, GestureDetector } from "react-native-gesture-handler";
import Animated, { useAnimatedStyle, useReducedMotion, useSharedValue, withSpring } from "react-native-reanimated";
import { MOTION, SPRING_PRESS, useTheme } from "@/theme";
import { Icon, Text } from "@/ui";

export interface GalleryPhotoAsset {
  id: string;
  uri: string;
  filename?: string;
}

export interface InAppPhotoGalleryProps {
  visible: boolean;
  /** Keyboard height in points for #15 keyboard-slot sync (defaults to 280 when unset/0). */
  keyboardHeight?: number;
  /** Called with selected photo URIs when the user taps "Attach N". */
  onSelectPhotos: (uris: string[]) => void;
  /** Called when the user closes or drags the gallery down past the close threshold. */
  onClose: () => void;
  /** Android / non-iOS fallback: triggers the zero-permission native System Photo Picker. */
  onFallbackSystemPicker?: () => void;
}

const GRID_COLUMNS = 3;
const TILE_GAP = 2;
const DEFAULT_KEYBOARD_SLOT_HEIGHT = 280;
const ASSET_PAGE_SIZE = 60;

interface MediaLibraryPermissionLike {
  granted?: boolean;
  canAskAgain?: boolean;
  accessPrivileges?: "all" | "limited" | "none";
}

interface MediaLibraryModuleLike {
  getPermissionsAsync: () => Promise<MediaLibraryPermissionLike>;
  requestPermissionsAsync: () => Promise<MediaLibraryPermissionLike>;
  getAssetsAsync: (options: { mediaType: "photo"; sortBy: ["creationTime"]; first: number }) => Promise<{
    assets: { id: string; uri: string; filename?: string }[];
  }>;
  presentPermissionsPickerAsync: () => Promise<void>;
}

/**
 * iOS-only keyboard-slot photo gallery with two-detent drag handle, Limited Library UX,
 * and tap or drag-to-multi-select. On Android (or any non-iOS platform) it renders `null`
 * and triggers `onFallbackSystemPicker` so Android stays on the zero-permission System Photo Picker.
 */
export function InAppPhotoGallery({
  visible,
  keyboardHeight = 0,
  onSelectPhotos,
  onClose,
  onFallbackSystemPicker,
}: InAppPhotoGalleryProps) {
  const isIos = shouldUseInAppPhotoGallery(Platform.OS);
  const fallbackFiredRef = useRef(false);

  useEffect(() => {
    if (isIos) return;
    if (visible && !fallbackFiredRef.current) {
      fallbackFiredRef.current = true;
      onFallbackSystemPicker?.();
    } else if (!visible) {
      fallbackFiredRef.current = false;
    }
  }, [isIos, visible, onFallbackSystemPicker]);

  if (!isIos || !visible) {
    return null;
  }

  return <IosPhotoGallerySheet keyboardHeight={keyboardHeight} onSelectPhotos={onSelectPhotos} onClose={onClose} />;
}

function IosPhotoGallerySheet({
  keyboardHeight,
  onSelectPhotos,
  onClose,
}: {
  keyboardHeight: number;
  onSelectPhotos: (uris: string[]) => void;
  onClose: () => void;
}) {
  const { colors, radius, spacing, warm } = useTheme();
  const reducedMotion = useReducedMotion();
  const [detent, setDetent] = useState<GalleryDetent>("keyboard");
  const [assets, setAssets] = useState<GalleryPhotoAsset[]>([]);
  const [loading, setLoading] = useState(true);
  const [accessPrivileges, setAccessPrivileges] = useState<"all" | "limited" | "none" | undefined>(undefined);
  const [denied, setDenied] = useState(false);
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [gridWidth, setGridWidth] = useState(0);

  const [dragState, setDragState] = useState<{
    anchor: number;
    initial: ReadonlySet<string>;
    mode: "select" | "deselect";
  } | null>(null);
  const mediaLibRef = useRef<MediaLibraryModuleLike | null>(null);

  const windowHeight = useMemo(() => {
    const h = Dimensions.get("window")?.height ?? 800;
    return h > 0 ? h : 800;
  }, []);

  const keyboardDetentHeight = keyboardHeight > 0 ? keyboardHeight : DEFAULT_KEYBOARD_SLOT_HEIGHT;
  const expandedDetentHeight = Math.max(keyboardDetentHeight, Math.round(windowHeight * GALLERY_DETENTS.expandedRatio));
  const targetHeight = detent === "expanded" ? expandedDetentHeight : keyboardDetentHeight;

  const heightSV = useSharedValue(targetHeight);
  useEffect(() => {
    heightSV.value = reducedMotion ? targetHeight : withSpring(targetHeight, SPRING_PRESS);
  }, [heightSV, targetHeight, reducedMotion]);

  const animatedContainerStyle = useAnimatedStyle(() => ({
    height: heightSV.value,
  }));

  const loadAssets = useCallback(async () => {
    try {
      const mod = (mediaLibRef.current ?? (await import("expo-media-library/legacy"))) as unknown as MediaLibraryModuleLike;
      mediaLibRef.current = mod;

      let perm = await mod.getPermissionsAsync();
      if (!perm.granted && perm.accessPrivileges !== "limited" && perm.canAskAgain !== false) {
        perm = await mod.requestPermissionsAsync();
      }
      setAccessPrivileges(perm.accessPrivileges);

      if (!perm.granted && perm.accessPrivileges !== "limited") {
        setDenied(true);
        setAssets([]);
        return;
      }

      setDenied(false);
      const page = await mod.getAssetsAsync({
        mediaType: "photo",
        sortBy: ["creationTime"],
        first: ASSET_PAGE_SIZE,
      });
      setAssets(page.assets.map((a) => ({ id: a.id, uri: a.uri, filename: a.filename })));
    } catch {
      setAssets([]);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    loadAssets().catch(() => undefined);
  }, [loadAssets]);

  const handleSelectMore = useCallback(() => {
    setLoading(true);
    const run = async () => {
      const mod = mediaLibRef.current ?? ((await import("expo-media-library/legacy")) as unknown as MediaLibraryModuleLike);
      mediaLibRef.current = mod;
      await mod.presentPermissionsPickerAsync();
      await loadAssets();
    };
    run().catch(() => setLoading(false));
  }, [loadAssets]);

  const itemIds = useMemo(() => assets.map((a) => a.id), [assets]);
  const selectionOrder = useMemo(() => {
    const map = new Map<string, number>();
    selectedIds.forEach((id, i) => map.set(id, i + 1));
    return map;
  }, [selectedIds]);

  const tileSize = useMemo(() => {
    if (gridWidth <= 0) return 100;
    return Math.floor((gridWidth - TILE_GAP * (GRID_COLUMNS - 1)) / GRID_COLUMNS);
  }, [gridWidth]);

  const toggleAsset = useCallback((id: string) => {
    setSelectedIds((prev) => (prev.includes(id) ? prev.filter((item) => item !== id) : [...prev, id]));
  }, []);

  const indexFromPoint = useCallback(
    (x: number, y: number): number | null => {
      if (assets.length === 0 || tileSize <= 0) return null;
      const step = tileSize + TILE_GAP;
      const col = Math.max(0, Math.min(GRID_COLUMNS - 1, Math.floor(x / step)));
      const row = Math.max(0, Math.floor(y / step));
      const idx = row * GRID_COLUMNS + col;
      if (idx < 0 || idx >= assets.length) return null;
      return idx;
    },
    [assets.length, tileSize],
  );

  const dragSelectGesture = useMemo(
    () =>
      Gesture.Pan()
        .runOnJS(true)
        .minDistance(16)
        .onStart((e) => {
          const idx = indexFromPoint(e.x, e.y);
          if (idx === null) return;
          const id = itemIds[idx];
          if (!id) return;
          const initial = new Set(selectedIds);
          const mode: "select" | "deselect" = initial.has(id) ? "deselect" : "select";
          setDragState({ anchor: idx, initial, mode });
          setSelectedIds(applyDragSelection(initial, itemIds, idx, idx, mode));
        })
        .onUpdate((e) => {
          if (!dragState) return;
          const current = indexFromPoint(e.x, e.y);
          if (current === null) return;
          setSelectedIds(applyDragSelection(dragState.initial, itemIds, dragState.anchor, current, dragState.mode));
        })
        .onEnd(() => {
          setDragState(null);
        }),
    [dragState, indexFromPoint, itemIds, selectedIds],
  );

  const detentGesture = useMemo(
    () =>
      Gesture.Pan()
        .runOnJS(true)
        .onEnd((e) => {
          const next = resolveGalleryDetent(detent, e.translationY, e.velocityY);
          if (next === "closed") {
            onClose();
          } else {
            setDetent(next);
          }
        }),
    [detent, onClose],
  );

  const handleAttach = useCallback(() => {
    const uriById = new Map(assets.map((a) => [a.id, a.uri]));
    const uris = selectedIds.map((id) => uriById.get(id)).filter((u): u is string => Boolean(u));
    if (uris.length > 0) {
      onSelectPhotos(uris);
    }
    setSelectedIds([]);
    onClose();
  }, [assets, onClose, onSelectPhotos, selectedIds]);

  const handleGridLayout = useCallback((e: LayoutChangeEvent) => {
    const w = Math.floor(e.nativeEvent.layout.width);
    setGridWidth((prev) => (prev === w ? prev : w));
  }, []);

  const sunFill = warm.sun ?? colors.accent;
  const sunInk = warm.sunInk ?? colors.surface;

  return (
    <Animated.View
      testID="ios-in-app-photo-gallery"
      accessibilityLabel="Recent photos"
      style={[
        styles.container,
        animatedContainerStyle,
        {
          height: targetHeight,
          backgroundColor: colors.surface,
          borderTopColor: colors.border,
          borderTopLeftRadius: radius.lg,
          borderTopRightRadius: radius.lg,
        },
      ]}
    >
      <GestureDetector gesture={detentGesture}>
        <View
          testID="ios-gallery-drag-handle"
          accessibilityRole="adjustable"
          accessibilityLabel={detent === "expanded" ? "Collapse photo gallery" : "Expand photo gallery"}
          style={styles.handleArea}
        >
          <View style={[styles.handlePill, { backgroundColor: colors.border }]} />
        </View>
      </GestureDetector>

      <View style={[styles.headerRow, { paddingHorizontal: spacing.md, paddingBottom: spacing.xs }]}>
        <Text variant="callout" weight="600">
          Recents
        </Text>
        <View style={[styles.headerActions, { gap: spacing.sm }]}>
          {selectedIds.length > 0 ? (
            <Pressable
              testID="ios-gallery-attach-btn"
              onPress={handleAttach}
              accessibilityRole="button"
              accessibilityLabel={`Attach ${selectedIds.length} selected photos`}
              style={({ pressed }) => [
                styles.attachBtn,
                { backgroundColor: sunFill, borderRadius: radius.pill },
                pressed && styles.pressed,
              ]}
            >
              <Text variant="footnote" weight="600" style={{ color: sunInk }}>
                {`Attach ${selectedIds.length}`}
              </Text>
            </Pressable>
          ) : null}
          <Pressable
            onPress={onClose}
            accessibilityRole="button"
            accessibilityLabel="Close photo gallery"
            hitSlop={8}
            style={({ pressed }) => [styles.closeBtn, pressed && styles.pressed]}
          >
            <Icon name="close" size={18} color={colors.textSecondary} />
          </Pressable>
        </View>
      </View>

      {accessPrivileges === "limited" ? (
        <View
          testID="ios-gallery-limited-banner"
          style={[
            styles.limitedBanner,
            {
              backgroundColor: colors.surfaceRaised,
              borderColor: colors.border,
              borderRadius: radius.md,
              marginHorizontal: spacing.md,
              marginBottom: spacing.xs,
              paddingHorizontal: spacing.sm + 2,
              paddingVertical: spacing.xs + 2,
            },
          ]}
        >
          <Text variant="caption" tone="secondary" style={styles.flexOne}>
            Showing selected photos only
          </Text>
          <Pressable
            testID="ios-gallery-select-more-btn"
            onPress={handleSelectMore}
            accessibilityRole="button"
            accessibilityLabel="Select more photos"
            hitSlop={6}
            style={({ pressed }) => pressed && styles.pressed}
          >
            <Text variant="caption" weight="600" tone="accent">
              Select more photos
            </Text>
          </Pressable>
        </View>
      ) : null}

      {loading ? (
        <View style={styles.center}>
          <ActivityIndicator color={colors.textSecondary} />
        </View>
      ) : denied ? (
        <View style={[styles.center, { paddingHorizontal: spacing.lg, gap: spacing.xs }]}>
          <Text variant="callout" weight="600">
            Photo access is off
          </Text>
          <Text variant="footnote" tone="secondary" align="center">
            Allow photo access in Settings to browse recent photos here.
          </Text>
        </View>
      ) : (
        <GestureDetector gesture={dragSelectGesture}>
          <View style={styles.flexOne} onLayout={handleGridLayout}>
            <FlatList
              data={assets}
              keyExtractor={(item) => item.id}
              numColumns={GRID_COLUMNS}
              columnWrapperStyle={GRID_COLUMNS > 1 ? styles.gridRow : undefined}
              contentContainerStyle={styles.gridContent}
              renderItem={({ item }) => {
                const badge = selectionOrder.get(item.id);
                const selected = badge !== undefined;
                return (
                  <Pressable
                    testID={`ios-gallery-item-${item.id}`}
                    onPress={() => toggleAsset(item.id)}
                    accessibilityRole="button"
                    accessibilityLabel={selected ? `Selected photo ${badge}` : `Select photo ${item.filename ?? item.id}`}
                    accessibilityState={{ selected }}
                    style={[
                      styles.tile,
                      {
                        width: tileSize,
                        height: tileSize,
                        borderColor: selected ? sunFill : "transparent",
                      },
                    ]}
                  >
                    <Image
                      source={{ uri: item.uri }}
                      style={StyleSheet.absoluteFill}
                      contentFit="cover"
                      recyclingKey={item.id}
                      transition={reducedMotion ? 0 : MOTION.instant}
                    />
                    {selected ? (
                      <View
                        testID={`ios-gallery-badge-${item.id}`}
                        style={[styles.badge, { backgroundColor: sunFill, borderColor: colors.surface }]}
                      >
                        <Text variant="caption" weight="700" style={{ color: sunInk }}>
                          {badge}
                        </Text>
                      </View>
                    ) : null}
                  </Pressable>
                );
              }}
            />
          </View>
        </GestureDetector>
      )}
    </Animated.View>
  );
}

const styles = StyleSheet.create({
  container: {
    borderTopWidth: StyleSheet.hairlineWidth,
    overflow: "hidden",
  },
  handleArea: {
    alignItems: "center",
    justifyContent: "center",
    paddingVertical: 8,
  },
  handlePill: {
    width: 36,
    height: 4,
    borderRadius: 2,
  },
  headerRow: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
  },
  headerActions: {
    flexDirection: "row",
    alignItems: "center",
  },
  attachBtn: {
    paddingHorizontal: 12,
    paddingVertical: 6,
  },
  closeBtn: {
    width: 28,
    height: 28,
    alignItems: "center",
    justifyContent: "center",
  },
  limitedBanner: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    borderWidth: StyleSheet.hairlineWidth,
  },
  flexOne: { flex: 1 },
  center: {
    flex: 1,
    alignItems: "center",
    justifyContent: "center",
  },
  gridContent: {
    gap: TILE_GAP,
    paddingBottom: 12,
  },
  gridRow: {
    gap: TILE_GAP,
  },
  tile: {
    position: "relative",
    overflow: "hidden",
    borderWidth: 2,
  },
  badge: {
    position: "absolute",
    top: 6,
    right: 6,
    minWidth: 22,
    height: 22,
    borderRadius: 11,
    borderWidth: 1.5,
    paddingHorizontal: 4,
    alignItems: "center",
    justifyContent: "center",
  },
  pressed: { opacity: 0.65 },
});
