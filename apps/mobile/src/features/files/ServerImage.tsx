import { useEffect, useMemo, useState } from "react";
import { ActivityIndicator, Image, StyleSheet, View, type ImageLoadEvent, type ImageStyle, type StyleProp } from "react-native";
import { isServerPath } from "@/api";
import { api, serverImageLoader } from "@/services";
import { useTheme } from "@/theme";
import { Icon } from "@/ui";
import { resolveImageAspectRatio, resolveThumbHashPlaceholder, withThumbWidth } from "./serverImageLoader";

export interface ServerImageProps {
  /** A server path (/uploads/…, /api/artifacts/<id>) or an https address. */
  path: string;
  /** Optional target pixel width for `/uploads/` thumbnails when supported by the server. */
  thumbWidth?: number;
  /** Optional intrinsic width in pixels for frame-0 aspect ratio reservation. */
  width?: number | null;
  /** Optional intrinsic height in pixels for frame-0 aspect ratio reservation. */
  height?: number | null;
  /** Optional base64-encoded ThumbHash placeholder shown immediately until the image loads. */
  thumbhash?: string | null;
  style?: StyleProp<ImageStyle>;
  resizeMode?: "cover" | "contain";
  accessibilityLabel?: string;
  /** Called once the image loads with positive intrinsic dimensions. */
  onImageSize?: (size: { width: number; height: number }) => void;
}

/**
 * A picture from OpenSecond's server, loaded over the authenticated transport tunnel when on relay
 * (or directly with session headers on LAN), reserving aspect ratio at frame 0 and showing an
 * instant blurred ThumbHash placeholder when available (or a spinner otherwise).
 */
export function ServerImage({
  path,
  thumbWidth,
  width,
  height,
  thumbhash,
  style,
  resizeMode = "cover",
  accessibilityLabel,
  onImageSize,
}: ServerImageProps) {
  const { colors } = useTheme();
  const isHttps = /^https:\/\//.test(path);
  const serverPath = isServerPath(path);
  const thumbFormat = thumbWidth ? "webp" : undefined;
  const requestPath = serverPath ? withThumbWidth(path, thumbWidth, thumbFormat) : path;
  // Route server images through the SQLite-indexed media LRU cache (and sealed tunnel when on relay).
  const useTransport = serverPath && serverImageLoader !== undefined;
  const [transportState, setTransportState] = useState<{ key: string; uri: string | null; failed: boolean } | null>(null);
  const [retryState, setRetryState] = useState<{ key: string; attempted: boolean }>({ key: requestPath, attempted: false });
  const retryAttempted = retryState.key === requestPath && retryState.attempted;
  const [imgState, setImgState] = useState<{ key: string; status: "shown" | "failed" } | null>(null);
  const cachedUri = useTransport && serverImageLoader && !retryAttempted ? serverImageLoader.getCachedUri(requestPath, path) : null;
  const resolvedTransportUri = cachedUri ?? (transportState?.key === requestPath ? transportState.uri : null);
  const transportFailed = cachedUri === null && transportState?.key === requestPath && transportState.failed;
  const needsFallbackThumb =
    !thumbWidth &&
    useTransport &&
    serverImageLoader !== undefined &&
    imgState?.key !== requestPath &&
    (cachedUri === null || transportState?.key === requestPath);
  const fallbackThumbUri = needsFallbackThumb ? serverImageLoader.getFallbackCachedUri(path) : null;

  useEffect(() => {
    if (!useTransport || !serverImageLoader) return;
    if (!retryAttempted && cachedUri !== null) return;
    const controller = new AbortController();
    let cancelled = false;
    const run = retryAttempted
      ? serverImageLoader
          .invalidate(requestPath, path)
          .catch(() => undefined)
          .then(() => (cancelled ? null : serverImageLoader.load(path, { thumbWidth, thumbFormat, signal: controller.signal })))
      : serverImageLoader.load(path, { thumbWidth, thumbFormat, signal: controller.signal });
    run
      .then((uri) => {
        if (!cancelled && uri !== null) setTransportState({ key: requestPath, uri, failed: false });
      })
      .catch(() => {
        if (!cancelled) setTransportState({ key: requestPath, uri: null, failed: true });
      });
    return () => {
      cancelled = true;
      controller.abort();
    };
  }, [useTransport, cachedUri, retryAttempted, path, requestPath, thumbWidth, thumbFormat]);

  // An https picture loads as itself, without the session; OpenSecond's own paths go through transport on relay or headers on LAN.
  const source = isHttps
    ? { uri: path }
    : useTransport
      ? resolvedTransportUri
        ? { uri: resolvedTransportUri }
        : null
      : serverPath
        ? api.files.source(requestPath)
        : null;
  const hasAttempt = isHttps || serverPath;
  const effectiveState =
    !hasAttempt || (transportFailed && fallbackThumbUri === null) ? "failed" : imgState?.key === requestPath ? imgState.status : "loading";
  const aspectRatio = useMemo(() => resolveImageAspectRatio({ width, height, thumbhash }), [width, height, thumbhash]);
  const placeholderUri = useMemo(() => resolveThumbHashPlaceholder(thumbhash), [thumbhash]);

  const handleLoad = (e: ImageLoadEvent) => {
    setImgState({ key: requestPath, status: "shown" });
    const size = e?.nativeEvent?.source;
    if (size && size.width > 0 && size.height > 0) {
      onImageSize?.({ width: size.width, height: size.height });
    }
  };
  const handleFallbackLoad = (e: ImageLoadEvent) => {
    const size = e?.nativeEvent?.source;
    if (size && size.width > 0 && size.height > 0) {
      onImageSize?.({ width: size.width, height: size.height });
    }
  };
  const handleError = () => {
    const currentUri = source?.uri ?? null;
    const isLocalFile = currentUri !== null && currentUri.startsWith("file://");
    if (useTransport && serverImageLoader && isLocalFile && !retryAttempted) {
      setTransportState({ key: requestPath, uri: null, failed: false });
      setImgState(null);
      setRetryState({ key: requestPath, attempted: true });
      return;
    }
    setImgState({ key: requestPath, status: "failed" });
  };

  const showSpinner = effectiveState === "loading" && fallbackThumbUri === null && placeholderUri === null && resolvedTransportUri === null;

  return (
    <View style={[styles.frame, { backgroundColor: colors.surfaceRaised }, aspectRatio !== null ? { aspectRatio } : undefined, style]}>
      {effectiveState !== "shown" && fallbackThumbUri !== null && (
        <Image
          testID="server-image-fallback-thumb"
          source={{ uri: fallbackThumbUri }}
          style={StyleSheet.absoluteFill}
          resizeMode={resizeMode}
          onLoad={handleFallbackLoad}
        />
      )}
      {effectiveState === "loading" && fallbackThumbUri === null && placeholderUri !== null && (
        <Image
          testID="server-image-placeholder"
          source={{ uri: placeholderUri }}
          style={StyleSheet.absoluteFill}
          resizeMode={resizeMode}
          blurRadius={2}
        />
      )}
      {source && (
        <Image
          source={source}
          style={StyleSheet.absoluteFill}
          resizeMode={resizeMode}
          onLoad={handleLoad}
          onError={handleError}
          accessibilityLabel={accessibilityLabel}
        />
      )}
      {(showSpinner || effectiveState === "failed") && (
        <View style={[StyleSheet.absoluteFill, styles.center]} pointerEvents="none">
          {showSpinner ? <ActivityIndicator color={colors.textTertiary} /> : <Icon name="image-outline" color={colors.textTertiary} />}
        </View>
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  frame: { overflow: "hidden" },
  center: { alignItems: "center", justifyContent: "center" },
});
