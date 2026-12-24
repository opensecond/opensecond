import { useEffect, useState } from "react";
import { ActivityIndicator, Image, StyleSheet, View, type ImageLoadEvent, type ImageStyle, type StyleProp } from "react-native";
import { isServerPath } from "@/api";
import { api, mobileTransport, serverImageLoader } from "@/services";
import { useTheme } from "@/theme";
import { Icon } from "@/ui";
import { withThumbWidth } from "./serverImageLoader";

export interface ServerImageProps {
  /** A server path (/uploads/…, /api/artifacts/<id>) or an https address. */
  path: string;
  /** Optional target pixel width for `/uploads/` thumbnails when supported by the server. */
  thumbWidth?: number;
  style?: StyleProp<ImageStyle>;
  resizeMode?: "cover" | "contain";
  accessibilityLabel?: string;
  /** Called once the image loads with positive intrinsic dimensions. */
  onImageSize?: (size: { width: number; height: number }) => void;
}

/**
 * A picture from OpenSecond's server, loaded over the authenticated transport tunnel when on relay
 * (or directly with session headers on LAN), with automatic fallback and a spinner until it lands.
 */
export function ServerImage({ path, thumbWidth, style, resizeMode = "cover", accessibilityLabel, onImageSize }: ServerImageProps) {
  const { colors } = useTheme();
  const isHttps = /^https:\/\//.test(path);
  const serverPath = isServerPath(path);
  const requestPath = serverPath ? withThumbWidth(path, thumbWidth) : path;
  const preferTransport =
    serverPath &&
    serverImageLoader !== undefined &&
    (mobileTransport?.getRouteKind?.() === "relay" || mobileTransport?.isRelayPrimary?.() === true);
  const [fallbackPath, setFallbackPath] = useState<string | null>(null);
  const fallbackToTransport = fallbackPath === requestPath;
  const useTransport = serverPath && serverImageLoader !== undefined && (preferTransport || fallbackToTransport);
  const cachedUri = useTransport && serverImageLoader ? serverImageLoader.getCachedUri(requestPath) : null;
  const [transportState, setTransportState] = useState<{ key: string; uri: string | null; failed: boolean } | null>(null);
  const resolvedTransportUri = cachedUri ?? (transportState?.key === requestPath ? transportState.uri : null);
  const transportFailed = cachedUri === null && transportState?.key === requestPath && transportState.failed;

  useEffect(() => {
    if (!useTransport || !serverImageLoader || cachedUri !== null) return;
    const controller = new AbortController();
    let cancelled = false;
    serverImageLoader
      .load(path, { thumbWidth, signal: controller.signal })
      .then((uri) => {
        if (!cancelled) setTransportState({ key: requestPath, uri, failed: false });
      })
      .catch(() => {
        if (!cancelled) setTransportState({ key: requestPath, uri: null, failed: true });
      });
    return () => {
      cancelled = true;
      controller.abort();
    };
  }, [useTransport, cachedUri, path, requestPath, thumbWidth]);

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
  const [imgState, setImgState] = useState<{ key: string; status: "shown" | "failed" } | null>(null);
  const effectiveState = !hasAttempt || transportFailed ? "failed" : imgState?.key === requestPath ? imgState.status : "loading";

  const handleLoad = (e: ImageLoadEvent) => {
    setImgState({ key: requestPath, status: "shown" });
    const size = e?.nativeEvent?.source;
    if (size && size.width > 0 && size.height > 0) {
      onImageSize?.({ width: size.width, height: size.height });
    }
  };
  const handleError = () => {
    if (!useTransport && serverPath && serverImageLoader !== undefined && !fallbackToTransport) {
      setFallbackPath(requestPath);
      return;
    }
    setImgState({ key: requestPath, status: "failed" });
  };

  return (
    <View style={[styles.frame, { backgroundColor: colors.surfaceRaised }, style]}>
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
      {effectiveState !== "shown" && (
        <View style={[StyleSheet.absoluteFill, styles.center]} pointerEvents="none">
          {effectiveState === "loading" ? (
            <ActivityIndicator color={colors.textTertiary} />
          ) : (
            <Icon name="image-outline" color={colors.textTertiary} />
          )}
        </View>
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  frame: { overflow: "hidden" },
  center: { alignItems: "center", justifyContent: "center" },
});
