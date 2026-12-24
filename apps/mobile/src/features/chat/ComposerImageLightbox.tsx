import { Image, Modal, Pressable, ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { VIEWER_BACKDROP, ZoomableImage } from "@/features/files/ZoomableImage";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import type { Upload } from "./uploads";

export interface ComposerImageLightboxProps {
  /** Attached draft images currently in the composer strip. */
  images: readonly Upload[];
  /** Upload id currently previewed, or null when hidden. */
  activeId: string | null;
  onSelect: (id: string) => void;
  onClose: () => void;
  onRemove: (id: string) => void;
}

function statusText(upload: Upload): string | null {
  if (upload.status === "failed") return upload.error ?? "Upload failed";
  if (upload.status === "compressing") return `Shrinking ${Math.round((upload.progress ?? 0) * 100)}%`;
  if (upload.status === "sending") return `Uploading ${Math.round((upload.progress ?? 0) * 100)}%`;
  return null;
}

/**
 * Full-screen draft attachment preview matching the chat image viewer framing (`VIEWER_BACKDROP`),
 * with pinch-to-zoom, close, multi-image selection strip, and Remove attachment action.
 */
export function ComposerImageLightbox({ images, activeId, onSelect, onClose, onRemove }: ComposerImageLightboxProps) {
  const { colors, radius, spacing } = useTheme();
  const insets = useSafeAreaInsets();
  const index = activeId ? images.findIndex((u) => u.id === activeId) : -1;
  if (index < 0) return null;

  const current = images[index]!;
  const detail = statusText(current);
  const subtitleParts: string[] = [];
  if (images.length > 1) subtitleParts.push(`${index + 1} / ${images.length}`);
  if (detail) subtitleParts.push(detail);
  const sourceProps = current.uri ? { localUri: current.uri } : current.file ? { path: current.file.url } : null;

  return (
    <Modal
      visible
      animationType="fade"
      presentationStyle="fullScreen"
      statusBarTranslucent
      navigationBarTranslucent
      onRequestClose={onClose}
      supportedOrientations={["portrait", "landscape"]}
    >
      <View testID="composer-image-lightbox" style={[styles.root, { backgroundColor: VIEWER_BACKDROP }]}>
        <View
          style={[
            styles.topBar,
            {
              paddingTop: Math.max(insets.top, spacing.sm) + spacing.xs,
              paddingLeft: Math.max(insets.left, spacing.lg),
              paddingRight: Math.max(insets.right, spacing.lg),
              paddingBottom: spacing.sm,
              gap: spacing.md,
            },
          ]}
        >
          <View style={styles.titleBlock}>
            <Text testID="composer-lightbox-title" variant="headline" numberOfLines={1} ellipsizeMode="middle" style={styles.whiteText}>
              {current.name}
            </Text>
            {subtitleParts.length > 0 && (
              <Text
                testID="composer-lightbox-subtitle"
                variant="caption"
                numberOfLines={1}
                style={current.status === "failed" ? { color: colors.warning } : styles.mutedText}
              >
                {subtitleParts.join(" · ")}
              </Text>
            )}
          </View>
          <Pressable
            testID="composer-lightbox-close"
            onPress={onClose}
            accessibilityRole="button"
            accessibilityLabel="Close preview"
            hitSlop={12}
            style={({ pressed }) => [styles.closeButton, pressed && styles.pressed]}
          >
            <Icon name="close" size={20} color="#FFFFFF" />
          </Pressable>
        </View>

        <View style={styles.stage}>
          {sourceProps ? <ZoomableImage key={current.id} {...sourceProps} accessibilityLabel={current.name} style={styles.fill} /> : null}
        </View>

        <View
          style={[
            styles.bottomBar,
            {
              paddingTop: spacing.sm,
              paddingBottom: Math.max(insets.bottom, spacing.md) + spacing.xs,
              paddingLeft: Math.max(insets.left, spacing.lg),
              paddingRight: Math.max(insets.right, spacing.lg),
              gap: spacing.md,
            },
          ]}
        >
          {images.length > 1 && (
            <ScrollView
              testID="composer-lightbox-strip"
              horizontal
              showsHorizontalScrollIndicator={false}
              contentContainerStyle={[styles.stripContent, { gap: spacing.sm }]}
            >
              {images.map((img, i) => {
                const selected = img.id === current.id;
                return (
                  <Pressable
                    key={img.id}
                    testID={`composer-lightbox-thumb-${img.id}`}
                    onPress={() => onSelect(img.id)}
                    accessibilityRole="button"
                    accessibilityLabel={`Show ${img.name}, ${i + 1} of ${images.length}`}
                    accessibilityState={{ selected }}
                    style={({ pressed }) => [
                      styles.stripThumb,
                      {
                        borderRadius: radius.sm,
                        borderColor: selected ? "#FFFFFF" : "rgba(255, 255, 255, 0.24)",
                        opacity: selected ? 1 : pressed ? 0.85 : 0.65,
                      },
                    ]}
                  >
                    <Image source={{ uri: img.thumb ?? img.uri }} style={StyleSheet.absoluteFill} />
                  </Pressable>
                );
              })}
            </ScrollView>
          )}

          <Pressable
            testID="composer-lightbox-remove"
            onPress={() => onRemove(current.id)}
            accessibilityRole="button"
            accessibilityLabel={`Remove attachment ${current.name}`}
            style={({ pressed }) => [
              styles.removeButton,
              {
                borderRadius: radius.pill,
                borderColor: colors.danger,
                gap: spacing.sm,
              },
              pressed && styles.pressed,
            ]}
          >
            <Icon name="trash-outline" size={18} color={colors.danger} />
            <Text variant="callout" weight="600" style={{ color: colors.danger }}>
              Remove attachment
            </Text>
          </Pressable>
        </View>
      </View>
    </Modal>
  );
}

const styles = StyleSheet.create({
  root: { flex: 1 },
  fill: { flex: 1 },
  topBar: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", zIndex: 2 },
  titleBlock: { flex: 1, minWidth: 0, gap: 2 },
  whiteText: { color: "#FFFFFF" },
  mutedText: { color: "rgba(255, 255, 255, 0.72)" },
  closeButton: {
    width: 36,
    height: 36,
    borderRadius: 18,
    backgroundColor: "rgba(255, 255, 255, 0.14)",
    alignItems: "center",
    justifyContent: "center",
  },
  stage: { flex: 1, minHeight: 0 },
  bottomBar: { alignItems: "center", zIndex: 2 },
  stripContent: { alignItems: "center", justifyContent: "center" },
  stripThumb: { width: 48, height: 48, overflow: "hidden", borderWidth: 2 },
  removeButton: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "center",
    minHeight: 44,
    paddingHorizontal: 18,
    borderWidth: 1,
    backgroundColor: "rgba(248, 113, 113, 0.14)",
  },
  pressed: { opacity: 0.7 },
});
