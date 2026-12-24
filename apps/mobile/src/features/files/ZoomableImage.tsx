import { useCallback, useEffect, useRef, useState } from "react";
import {
  Image,
  PanResponder,
  Platform,
  Pressable,
  ScrollView,
  StyleSheet,
  View,
  type GestureResponderEvent,
  type ImageLoadEvent,
  type LayoutChangeEvent,
  type NativeScrollEvent,
  type NativeSyntheticEvent,
  type NativeTouchEvent,
  type ScrollViewInstance,
  type StyleProp,
  type ViewStyle,
} from "react-native";
import Animated, {
  Easing,
  cancelAnimation,
  useAnimatedStyle,
  useReducedMotion,
  useSharedValue,
  withTiming,
  type SharedValue,
} from "react-native-reanimated";
import { ServerImage } from "./ServerImage";
import {
  DOUBLE_TAP_ZOOM_SCALE,
  MAX_ZOOM_SCALE,
  MIN_ZOOM_SCALE,
  TAP_MAX_MOVEMENT,
  VIEWER_BACKDROP,
  clampPan,
  doubleTapTransform,
  isDoubleTap,
  isZoomedScale,
  pinchTransform,
  resetZoomRect,
  touchDistance,
  touchMidpoint,
  zoomRectForDoubleTap,
  type Point,
  type Size,
  type TapRecord,
  type ZoomRect,
  type ZoomTransform,
} from "./zoomMath";

export * from "./zoomMath";

export type ZoomableImageProps = (
  | {
      /** A server path (/uploads/…, /api/artifacts/<id>) or an https address. */
      path: string;
      localUri?: never;
    }
  | {
      /** A local device image URI (file://, content://, ph://) for draft attachment previews. */
      localUri: string;
      path?: never;
    }
) & {
  accessibilityLabel?: string;
  style?: StyleProp<ViewStyle>;
};

const REST_TRANSFORM: ZoomTransform = { scale: MIN_ZOOM_SCALE, translateX: 0, translateY: 0 };
const DOUBLE_TAP_DURATION_MS = 220;

type GestureMode = "idle" | "tap-candidate" | "pan" | "pinch";

interface PanStart {
  point: Point;
  transform: ZoomTransform;
}

interface PinchStart {
  distance: number;
  focal: Point;
  transform: ZoomTransform;
}

interface TapStart {
  point: Point;
  moved: boolean;
}

function touchPoint(touch: NativeTouchEvent): Point {
  return { x: touch.locationX, y: touch.locationY };
}

/**
 * Full-screen image container with pinch-to-zoom (`1x`–`5x`), double-tap zoom toggle (`1x` <-> `2.5x`),
 * and bounded panning when zoomed.
 */
export function ZoomableImage({ path, localUri, accessibilityLabel, style }: ZoomableImageProps) {
  const reducedMotion = useReducedMotion();
  const sourceProps = localUri !== undefined ? { localUri } : { path };
  if (Platform.OS === "ios") {
    return <IosZoomableImage {...sourceProps} accessibilityLabel={accessibilityLabel} style={style} reducedMotion={reducedMotion} />;
  }
  return <AndroidZoomableImage {...sourceProps} accessibilityLabel={accessibilityLabel} style={style} reducedMotion={reducedMotion} />;
}

type PlatformZoomProps = ZoomableImageProps & {
  reducedMotion: boolean;
};

function IosZoomableImage({ path, localUri, accessibilityLabel, style, reducedMotion }: PlatformZoomProps) {
  const sourceKey = localUri ?? path;
  const scrollRef = useRef<ScrollViewInstance>(null);
  const viewportRef = useRef<Size>({ width: 0, height: 0 });
  const [viewport, setViewport] = useState<Size>({ width: 0, height: 0 });
  const zoomScaleRef = useRef(MIN_ZOOM_SCALE);
  const lastTapRef = useRef<TapRecord | null>(null);

  const zoomTo = useCallback((rect: ZoomRect, animated: boolean) => {
    const scroll = scrollRef.current;
    if (!scroll) return;
    const responder = typeof scroll.scrollResponderZoomTo === "function" ? scroll : scroll.getScrollResponder?.();
    // Pass `animated` in both positions: RN's ScrollView checks `'animated' in rect` to skip a deprecation
    // warning, deletes `rect.animated`, and forwards the second argument to the native `zoomToRect` command.
    responder?.scrollResponderZoomTo({ ...rect, animated }, animated);
  }, []);

  useEffect(() => {
    lastTapRef.current = null;
    zoomScaleRef.current = MIN_ZOOM_SCALE;
    const vp = viewportRef.current;
    if (vp.width > 0 && vp.height > 0) {
      zoomTo(resetZoomRect(vp), false);
    }
  }, [sourceKey, zoomTo]);

  const handleLayout = useCallback((e: LayoutChangeEvent) => {
    const { width, height } = e.nativeEvent.layout;
    if (width <= 0 || height <= 0) return;
    const prev = viewportRef.current;
    if (prev.width === width && prev.height === height) return;
    const next = { width, height };
    viewportRef.current = next;
    setViewport(next);
  }, []);

  const syncZoomScale = useCallback((e: NativeSyntheticEvent<NativeScrollEvent>) => {
    const scale = e.nativeEvent?.zoomScale;
    if (typeof scale === "number" && Number.isFinite(scale)) {
      zoomScaleRef.current = scale;
    }
  }, []);

  const handlePress = useCallback(
    (e: GestureResponderEvent) => {
      const vp = viewportRef.current;
      if (vp.width <= 0 || vp.height <= 0) return;
      const point = { x: e.nativeEvent.locationX, y: e.nativeEvent.locationY };
      const now = Date.now();
      if (!isDoubleTap(lastTapRef.current, { time: now, point })) {
        lastTapRef.current = { time: now, point };
        return;
      }
      lastTapRef.current = null;
      const zoomingOut = isZoomedScale(zoomScaleRef.current);
      const rect = zoomingOut ? resetZoomRect(vp) : zoomRectForDoubleTap(point, vp, DOUBLE_TAP_ZOOM_SCALE);
      zoomScaleRef.current = zoomingOut ? MIN_ZOOM_SCALE : DOUBLE_TAP_ZOOM_SCALE;
      zoomTo(rect, !reducedMotion);
    },
    [zoomTo, reducedMotion],
  );

  const contentStyle = viewport.width > 0 && viewport.height > 0 ? { width: viewport.width, height: viewport.height } : styles.fill;

  return (
    <View style={[styles.viewport, style]} onLayout={handleLayout}>
      <ScrollView
        ref={scrollRef}
        style={styles.fill}
        contentContainerStyle={contentStyle}
        maximumZoomScale={MAX_ZOOM_SCALE}
        minimumZoomScale={MIN_ZOOM_SCALE}
        bouncesZoom
        bounces
        alwaysBounceVertical={false}
        alwaysBounceHorizontal={false}
        centerContent
        contentInsetAdjustmentBehavior="never"
        pinchGestureEnabled
        scrollEnabled
        showsHorizontalScrollIndicator={false}
        showsVerticalScrollIndicator={false}
        scrollEventThrottle={16}
        onScroll={syncZoomScale}
        onScrollEndDrag={syncZoomScale}
        onMomentumScrollEnd={syncZoomScale}
      >
        <Pressable onPress={handlePress} style={contentStyle} accessibilityRole="image" accessibilityLabel={accessibilityLabel}>
          {localUri !== undefined ? (
            <Image
              source={{ uri: localUri }}
              resizeMode="contain"
              style={[styles.fill, styles.transparent]}
              accessibilityLabel={accessibilityLabel}
            />
          ) : (
            <ServerImage
              path={path}
              resizeMode="contain"
              style={[styles.fill, styles.transparent]}
              accessibilityLabel={accessibilityLabel}
            />
          )}
        </Pressable>
      </ScrollView>
    </View>
  );
}

function createAndroidZoomController(
  scale: SharedValue<number>,
  translateX: SharedValue<number>,
  translateY: SharedValue<number>,
  initialReducedMotion: boolean,
) {
  let viewport: Size = { width: 0, height: 0 };
  let imageSize: Size | null = null;
  let transform: ZoomTransform = REST_TRANSFORM;
  let mode: GestureMode = "idle";
  let panStart: PanStart | null = null;
  let pinchStart: PinchStart | null = null;
  let tapStart: TapStart | null = null;
  let lastTap: TapRecord | null = null;
  let reducedMotion = initialReducedMotion;

  const applyTransform = (next: ZoomTransform, animate: boolean) => {
    transform = next;
    if (animate && !reducedMotion) {
      const timing = { duration: DOUBLE_TAP_DURATION_MS, easing: Easing.out(Easing.cubic) };
      scale.set(withTiming(next.scale, timing));
      translateX.set(withTiming(next.translateX, timing));
      translateY.set(withTiming(next.translateY, timing));
      return;
    }
    cancelAnimation(scale);
    cancelAnimation(translateX);
    cancelAnimation(translateY);
    scale.set(next.scale);
    translateX.set(next.translateX);
    translateY.set(next.translateY);
  };

  const panResponder = PanResponder.create({
    onStartShouldSetPanResponder: () => true,
    onMoveShouldSetPanResponder: (_evt, gs) => gs.numberActiveTouches >= 2 || isZoomedScale(transform.scale),
    onPanResponderTerminationRequest: () => !isZoomedScale(transform.scale) && mode !== "pinch",
    onPanResponderGrant: (evt) => {
      cancelAnimation(scale);
      cancelAnimation(translateX);
      cancelAnimation(translateY);

      const touches = evt.nativeEvent.touches;
      const first = touches[0];
      const second = touches[1];
      if (touches.length >= 2 && first && second) {
        const p1 = touchPoint(first);
        const p2 = touchPoint(second);
        mode = "pinch";
        tapStart = null;
        panStart = null;
        pinchStart = {
          distance: Math.max(1, touchDistance(p1, p2)),
          focal: touchMidpoint(p1, p2),
          transform,
        };
        return;
      }

      if (first) {
        const point = touchPoint(first);
        mode = "tap-candidate";
        pinchStart = null;
        tapStart = { point, moved: false };
        panStart = { point, transform };
      }
    },
    onPanResponderMove: (evt) => {
      const touches = evt.nativeEvent.touches;
      const first = touches[0];
      const second = touches[1];

      if (touches.length >= 2 && first && second) {
        const p1 = touchPoint(first);
        const p2 = touchPoint(second);
        const currentDistance = Math.max(1, touchDistance(p1, p2));
        const currentFocal = touchMidpoint(p1, p2);

        if (mode !== "pinch" || !pinchStart) {
          mode = "pinch";
          tapStart = null;
          panStart = null;
          pinchStart = {
            distance: currentDistance,
            focal: currentFocal,
            transform,
          };
          return;
        }

        const next = pinchTransform(
          pinchStart.transform,
          pinchStart.focal,
          currentFocal,
          currentDistance / pinchStart.distance,
          viewport,
          imageSize,
        );
        applyTransform(next, false);
        return;
      }

      if (touches.length === 1 && first) {
        const point = touchPoint(first);
        if (mode === "pinch") {
          mode = "pan";
          pinchStart = null;
          panStart = { point, transform };
          return;
        }

        if (tapStart && touchDistance(tapStart.point, point) > TAP_MAX_MOVEMENT) {
          tapStart.moved = true;
          mode = "pan";
        }

        if (isZoomedScale(transform.scale)) {
          if (!panStart) {
            panStart = { point, transform };
            return;
          }
          const dx = point.x - panStart.point.x;
          const dy = point.y - panStart.point.y;
          const currentScale = panStart.transform.scale;
          const clamped = clampPan(
            {
              x: panStart.transform.translateX + dx,
              y: panStart.transform.translateY + dy,
            },
            viewport,
            currentScale,
            imageSize,
          );
          applyTransform({ scale: currentScale, translateX: clamped.x, translateY: clamped.y }, false);
        }
      }
    },
    onPanResponderRelease: () => {
      if (mode === "tap-candidate" && tapStart && !tapStart.moved) {
        const now = Date.now();
        if (isDoubleTap(lastTap, { time: now, point: tapStart.point })) {
          lastTap = null;
          const next = doubleTapTransform(transform, tapStart.point, viewport, imageSize, DOUBLE_TAP_ZOOM_SCALE);
          applyTransform(next, true);
        } else {
          lastTap = { time: now, point: tapStart.point };
        }
      } else {
        lastTap = null;
        if (!isZoomedScale(transform.scale)) {
          applyTransform(REST_TRANSFORM, true);
        }
      }

      mode = "idle";
      panStart = null;
      pinchStart = null;
      tapStart = null;
    },
    onPanResponderTerminate: () => {
      mode = "idle";
      panStart = null;
      pinchStart = null;
      tapStart = null;
      if (!isZoomedScale(transform.scale)) {
        applyTransform(REST_TRANSFORM, false);
      } else {
        const clamped = clampPan({ x: transform.translateX, y: transform.translateY }, viewport, transform.scale, imageSize);
        applyTransform({ scale: transform.scale, translateX: clamped.x, translateY: clamped.y }, false);
      }
    },
  });

  const onLayout = (e: LayoutChangeEvent) => {
    const { width, height } = e.nativeEvent.layout;
    if (width <= 0 || height <= 0) return;
    viewport = { width, height };
    if (isZoomedScale(transform.scale)) {
      const clamped = clampPan({ x: transform.translateX, y: transform.translateY }, viewport, transform.scale, imageSize);
      applyTransform({ scale: transform.scale, translateX: clamped.x, translateY: clamped.y }, false);
    }
  };

  const onImageSize = (size: Size) => {
    imageSize = size;
    if (isZoomedScale(transform.scale)) {
      const clamped = clampPan({ x: transform.translateX, y: transform.translateY }, viewport, transform.scale, imageSize);
      applyTransform({ scale: transform.scale, translateX: clamped.x, translateY: clamped.y }, false);
    }
  };

  const setReducedMotion = (reduced: boolean) => {
    reducedMotion = reduced;
  };

  const reset = () => {
    imageSize = null;
    lastTap = null;
    mode = "idle";
    panStart = null;
    pinchStart = null;
    tapStart = null;
    applyTransform(REST_TRANSFORM, false);
  };

  return {
    panHandlers: panResponder.panHandlers,
    onLayout,
    onImageSize,
    setReducedMotion,
    reset,
  };
}

function AndroidZoomableImage({ path, localUri, accessibilityLabel, style, reducedMotion }: PlatformZoomProps) {
  const sourceKey = localUri ?? path;
  const scale = useSharedValue(MIN_ZOOM_SCALE);
  const translateX = useSharedValue(0);
  const translateY = useSharedValue(0);
  const [controller] = useState(() => createAndroidZoomController(scale, translateX, translateY, reducedMotion));

  const animatedStyle = useAnimatedStyle(() => ({
    transform: [{ translateX: translateX.value }, { translateY: translateY.value }, { scale: scale.value }],
  }));

  const handleLocalLoad = useCallback(
    (e: ImageLoadEvent) => {
      const size = e?.nativeEvent?.source;
      if (size && size.width > 0 && size.height > 0) {
        controller.onImageSize({ width: size.width, height: size.height });
      }
    },
    [controller],
  );

  useEffect(() => {
    controller.setReducedMotion(reducedMotion);
  }, [controller, reducedMotion]);

  useEffect(() => {
    controller.reset();
  }, [controller, sourceKey]);

  return (
    <View
      style={[styles.viewport, style]}
      onLayout={controller.onLayout}
      accessible
      accessibilityRole="image"
      accessibilityLabel={accessibilityLabel}
      {...controller.panHandlers}
    >
      {/* Keep pointerEvents="none" so PanResponder touch coordinates always stay in unscaled viewport space. */}
      <Animated.View pointerEvents="none" style={[styles.fill, animatedStyle]}>
        {localUri !== undefined ? (
          <Image source={{ uri: localUri }} resizeMode="contain" style={[styles.fill, styles.transparent]} onLoad={handleLocalLoad} />
        ) : (
          <ServerImage path={path} resizeMode="contain" style={[styles.fill, styles.transparent]} onImageSize={controller.onImageSize} />
        )}
      </Animated.View>
    </View>
  );
}

const styles = StyleSheet.create({
  viewport: { flex: 1, overflow: "hidden", backgroundColor: VIEWER_BACKDROP },
  fill: { flex: 1 },
  transparent: { backgroundColor: "transparent" },
});
