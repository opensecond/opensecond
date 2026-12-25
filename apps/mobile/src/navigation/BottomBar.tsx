import { BlurView } from "expo-blur";
import { GlassView, isLiquidGlassAvailable } from "expo-glass-effect";
import { useEffect, type ComponentRef, type RefObject } from "react";
import { Platform, Pressable, StyleSheet, View, useWindowDimensions } from "react-native";
import Animated, { Easing, useAnimatedStyle, useReducedMotion, useSharedValue, withTiming } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import Svg, { Circle, Path } from "react-native-svg";
import { shortEmberName } from "@/features/ember/name";
import { OwnerAvatar } from "@/features/more/OwnerAvatar";
import { ringArcSegments, type RingIssueState, type TeammateRingSummary } from "@/features/team/rings";
import { minTap, useTheme } from "@/theme";
import { SUN, SUN_INK } from "@/theme/warm";
import { TeammateAvatar, Text, useReduceTransparency } from "@/ui";

/** Height of the floating glass bottom navigation capsule, in points. */
export const BOTTOM_BAR_HEIGHT = 64;

/** Vertical inset between the floating capsule and the bottom edge of the screen. */
export function bottomBarBottom(bottomInset: number): number {
  return Math.max(bottomInset - 12, 12);
}

/** Bottom scroll padding needed so list content clears the floating capsule comfortably. */
export function bottomBarSpace(bottomInset: number): number {
  return BOTTOM_BAR_HEIGHT + bottomBarBottom(bottomInset) + 18;
}

export interface BottomBarProps {
  activeTab: "Home" | "You";
  mainName: string;
  mainRing?: TeammateRingSummary | null;
  chatsBadge: number;
  mainWaiting: number;
  mainUnread: number;
  hidden?: boolean;
  /** Android BlurView target wrapping the scrolling tab content behind the floating capsule. */
  blurTarget?: RefObject<ComponentRef<typeof View> | null>;
  onSelectTab: (tab: "Home" | "You") => void;
  onOpenMain: () => void;
}

const liquid = isLiquidGlassAvailable();
const CAPSULE_PADDING = 4;
const CAPSULE_BORDER = 1;
const PILL_HEIGHT = BOTTOM_BAR_HEIGHT - CAPSULE_PADDING * 2 - CAPSULE_BORDER * 2;
const MAIN_RING_BOX = 36;
const MAIN_RING_RADIUS = 16;
const MAIN_FACE_SIZE = 28;
const SLIDE_EASING = Easing.bezier(0.25, 0.9, 0.3, 1);

function badgeText(count: number): string {
  return count > 99 ? "99+" : String(count);
}

function ChatsIcon({ active, color }: { active: boolean; color: string }) {
  return (
    <Svg width={26} height={26} viewBox="0 0 24 24" fill="none">
      <Path
        d="M9.3 3.7c-4.2 0-7.5 2.7-7.5 6.2 0 1.7.8 3.2 2 4.3l-.5 2.5c-.1.5.3.8.7.7l2.9-1c.8.2 1.6.3 2.4.3 4.2 0 7.5-2.8 7.5-6.8S13.5 3.7 9.3 3.7Z"
        stroke={color}
        strokeWidth={1.7}
        strokeLinecap="round"
        strokeLinejoin="round"
        fill={active ? color : "none"}
      />
      <Path
        d="M19.3 8.9c1.8 1 2.9 2.6 2.9 4.5 0 1.5-.7 2.8-1.8 3.8l.4 2.1c.1.4-.3.7-.7.6l-2.5-.9c-.7.2-1.4.3-2.1.3-1.9 0-3.6-.7-4.8-1.7"
        stroke={color}
        strokeWidth={1.7}
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </Svg>
  );
}

function MainRingAvatar({ name, ring, hasWaitingBadge }: { name: string; ring?: TeammateRingSummary | null; hasWaitingBadge: boolean }) {
  const { warm } = useTheme();
  const stateColors: Record<RingIssueState, string> = {
    needs: warm.ringNeeds,
    moving: warm.ringMoving,
    paused: warm.ringUpNext,
    waiting: warm.ringUpNext,
  };
  const states: RingIssueState[] = (ring?.issues ?? []).map((i) => i.state).filter((s): s is RingIssueState => s !== "done");
  const segments = ringArcSegments(states, MAIN_RING_RADIUS);
  const center = MAIN_RING_BOX / 2;
  const rotation = hasWaitingBadge ? -16 : -90;

  return (
    <View style={styles.mainFaceWrap} pointerEvents="none">
      <Svg width={MAIN_RING_BOX} height={MAIN_RING_BOX} viewBox={`0 0 ${MAIN_RING_BOX} ${MAIN_RING_BOX}`} style={styles.mainRingSvg}>
        {segments.length === 0 ? (
          <Circle cx={center} cy={center} r={MAIN_RING_RADIUS} stroke={warm.ringTrack} strokeWidth={2.6} fill="none" />
        ) : (
          segments.map((seg, idx) => (
            <Circle
              key={`${seg.state}-${idx}`}
              cx={center}
              cy={center}
              r={MAIN_RING_RADIUS}
              stroke={stateColors[seg.state]}
              strokeWidth={2.6}
              strokeLinecap="round"
              fill="none"
              strokeDasharray={seg.dashArray}
              strokeDashoffset={seg.dashOffset}
              transform={`rotate(${rotation} ${center} ${center})`}
            />
          ))
        )}
      </Svg>
      <View style={styles.mainAvatarInner}>
        <TeammateAvatar role="lead" name={name} state="idle" size={MAIN_FACE_SIZE} lead={false} />
      </View>
    </View>
  );
}

/**
 * Floating glass capsule bottom bar with Chats, the owner's main agent shortcut, and You.
 * The selected pill slides only between Chats and You; the center shortcut never holds selection.
 * Uses real see-through glass where supported, with a solid fallback for Reduce Transparency.
 */
export function BottomBar({
  activeTab,
  mainName,
  mainRing,
  chatsBadge,
  mainWaiting,
  mainUnread,
  hidden = false,
  blurTarget,
  onSelectTab,
  onOpenMain,
}: BottomBarProps) {
  const { colors, scheme, warm } = useTheme();
  const insets = useSafeAreaInsets();
  const { width: windowWidth } = useWindowDimensions();
  const reduceTransparency = useReduceTransparency();
  const reducedMotion = useReducedMotion() === true;
  const dark = scheme === "dark";

  const capsuleWidth = Math.max(240, Math.min(344, windowWidth - 24));
  const slotWidth = (capsuleWidth - CAPSULE_PADDING * 2 - CAPSULE_BORDER * 2) / 3;
  const bottom = bottomBarBottom(insets.bottom);
  const targetIndex = activeTab === "Home" ? 0 : 2;
  const hideOffset = BOTTOM_BAR_HEIGHT + bottom + 40;

  const pillX = useSharedValue(targetIndex * slotWidth);
  const barY = useSharedValue(hidden ? hideOffset : 0);
  const barOpacity = useSharedValue(hidden ? 0 : 1);

  useEffect(() => {
    const dest = targetIndex * slotWidth;
    pillX.value = reducedMotion ? dest : withTiming(dest, { duration: 300, easing: SLIDE_EASING });
  }, [targetIndex, slotWidth, reducedMotion, pillX]);

  useEffect(() => {
    const destY = hidden ? hideOffset : 0;
    const destOpacity = hidden ? 0 : 1;
    if (reducedMotion) {
      barY.value = destY;
      barOpacity.value = destOpacity;
    } else {
      barY.value = withTiming(destY, { duration: 220, easing: SLIDE_EASING });
      barOpacity.value = withTiming(destOpacity, { duration: 180 });
    }
  }, [hidden, hideOffset, reducedMotion, barY, barOpacity]);

  const animatedBarStyle = useAnimatedStyle(() => ({
    transform: [{ translateY: barY.value }],
    opacity: barOpacity.value,
  }));

  const animatedPillStyle = useAnimatedStyle(() => ({
    transform: [{ translateX: pillX.value }],
  }));

  const shortMainName = shortEmberName(mainName, 12);
  const chatsLabel = chatsBadge > 0 ? `Chats, ${chatsBadge} ${chatsBadge === 1 ? "chat" : "chats"} with something new` : "Chats";
  const mainLabel =
    mainWaiting > 0
      ? `${mainName}, ${mainWaiting} ${mainWaiting === 1 ? "question" : "questions"} waiting for you. Opens chat`
      : mainUnread > 0
        ? `${mainName}, new message. Opens chat`
        : `${mainName}. Opens chat`;

  return (
    <Animated.View
      testID="bottom-bar"
      pointerEvents={hidden ? "none" : "box-none"}
      accessibilityElementsHidden={hidden}
      importantForAccessibility={hidden ? "no-hide-descendants" : "auto"}
      style={[
        styles.outer,
        {
          bottom,
          width: capsuleWidth,
          marginLeft: -capsuleWidth / 2,
        },
        reduceTransparency || Platform.OS === "ios"
          ? {
              shadowColor: warm.glassShadow,
              shadowOpacity: dark ? 0.5 : 0.18,
              shadowRadius: 18,
              shadowOffset: { width: 0, height: 10 },
            }
          : null,
        animatedBarStyle,
      ]}
    >
      <View
        testID={reduceTransparency ? "bottom-bar-surface-solid" : "bottom-bar-surface-glass"}
        style={[
          styles.clip,
          {
            borderColor: warm.barRimEdge,
            backgroundColor: reduceTransparency ? warm.barGlassSolid : "transparent",
          },
          reduceTransparency ? styles.solidElevation : null,
        ]}
      >
        {!reduceTransparency ? (
          Platform.OS === "ios" && liquid ? (
            <GlassView
              glassEffectStyle="regular"
              isInteractive
              tintColor={warm.barGlassTint}
              colorScheme={scheme}
              style={StyleSheet.absoluteFill}
            />
          ) : Platform.OS === "ios" ? (
            <>
              <BlurView
                tint={dark ? "systemChromeMaterialDark" : "systemChromeMaterialLight"}
                intensity={55}
                style={StyleSheet.absoluteFill}
              />
              <View pointerEvents="none" style={[StyleSheet.absoluteFill, { backgroundColor: warm.barGlassTint }]} />
            </>
          ) : (
            <>
              <BlurView
                blurTarget={blurTarget}
                blurMethod="dimezisBlurView"
                tint={dark ? "dark" : "light"}
                intensity={45}
                style={[StyleSheet.absoluteFill, styles.androidBlur]}
              />
              <View pointerEvents="none" style={[StyleSheet.absoluteFill, { backgroundColor: warm.barGlassAndroidTint }]} />
            </>
          )
        ) : null}

        <View pointerEvents="none" style={[styles.topRim, { backgroundColor: warm.barRimTop, opacity: dark ? 0.45 : 0.85 }]} />

        <Animated.View
          testID="bottom-bar-selected-pill"
          pointerEvents="none"
          style={[
            styles.selectedPill,
            {
              width: slotWidth,
              backgroundColor: warm.barPillSelected,
            },
            animatedPillStyle,
          ]}
        />

        <View accessibilityRole="tablist" accessibilityLabel="Main navigation" style={styles.row}>
          <Pressable
            testID="bottom-bar-chats"
            onPress={() => onSelectTab("Home")}
            accessibilityRole="tab"
            accessibilityState={{ selected: activeTab === "Home" }}
            accessibilityLabel={chatsLabel}
            style={({ pressed }) => [styles.slot, pressed && styles.pressed]}
          >
            <View style={styles.iconBox}>
              <ChatsIcon active={activeTab === "Home"} color={colors.text} />
              {chatsBadge > 0 ? (
                <View testID="bottom-bar-chats-badge" style={[styles.badge, { borderColor: warm.barGlassSolid }]}>
                  <Text style={styles.badgeLabel}>{badgeText(chatsBadge)}</Text>
                </View>
              ) : null}
            </View>
            <Text
              numberOfLines={1}
              style={[
                styles.label,
                {
                  color: colors.text,
                  fontWeight: activeTab === "Home" ? "600" : "500",
                },
              ]}
            >
              Chats
            </Text>
          </Pressable>

          <Pressable
            testID="bottom-bar-main"
            onPress={onOpenMain}
            accessibilityRole="button"
            accessibilityLabel={mainLabel}
            style={({ pressed }) => [styles.slot, pressed && styles.mainPressed]}
          >
            <View style={styles.mainIconBox}>
              <MainRingAvatar name={mainName} ring={mainRing} hasWaitingBadge={mainWaiting > 0} />
              {mainWaiting > 0 ? (
                <View testID="bottom-bar-main-badge" style={[styles.mainBadge, { borderColor: warm.barGlassSolid }]}>
                  <Text style={styles.badgeLabel}>{badgeText(mainWaiting)}</Text>
                </View>
              ) : mainUnread > 0 ? (
                <View testID="bottom-bar-main-dot" style={[styles.mainDot, { backgroundColor: colors.text }]} />
              ) : null}
            </View>
            <Text numberOfLines={1} style={[styles.label, { color: colors.text, fontWeight: "500" }]}>
              {shortMainName}
            </Text>
          </Pressable>

          <Pressable
            testID="bottom-bar-you"
            onPress={() => onSelectTab("You")}
            accessibilityRole="tab"
            accessibilityState={{ selected: activeTab === "You" }}
            accessibilityLabel="You"
            style={({ pressed }) => [styles.slot, pressed && styles.pressed]}
          >
            <View style={styles.iconBox}>
              <OwnerAvatar size={26} active={activeTab === "You"} />
            </View>
            <Text
              numberOfLines={1}
              style={[
                styles.label,
                {
                  color: colors.text,
                  fontWeight: activeTab === "You" ? "600" : "500",
                },
              ]}
            >
              You
            </Text>
          </Pressable>
        </View>
      </View>
    </Animated.View>
  );
}

const styles = StyleSheet.create({
  outer: {
    position: "absolute",
    left: "50%",
    height: BOTTOM_BAR_HEIGHT,
    zIndex: 40,
  },
  clip: {
    flex: 1,
    borderRadius: BOTTOM_BAR_HEIGHT / 2,
    borderWidth: CAPSULE_BORDER,
    padding: CAPSULE_PADDING,
    overflow: "hidden",
  },
  androidBlur: {
    borderRadius: BOTTOM_BAR_HEIGHT / 2,
  },
  solidElevation: {
    elevation: 8,
  },
  topRim: {
    position: "absolute",
    top: 0,
    left: 22,
    right: 22,
    height: 1,
  },
  selectedPill: {
    position: "absolute",
    top: CAPSULE_PADDING,
    left: CAPSULE_PADDING,
    height: PILL_HEIGHT,
    borderRadius: PILL_HEIGHT / 2,
  },
  row: {
    flex: 1,
    flexDirection: "row",
    alignItems: "center",
  },
  slot: {
    flex: 1,
    height: PILL_HEIGHT,
    minWidth: minTap,
    borderRadius: PILL_HEIGHT / 2,
    alignItems: "center",
    justifyContent: "center",
    gap: 2,
  },
  pressed: {
    opacity: 0.78,
  },
  mainPressed: {
    transform: [{ scale: 0.94 }],
  },
  iconBox: {
    height: 28,
    minWidth: 28,
    alignItems: "center",
    justifyContent: "center",
  },
  mainIconBox: {
    height: 30,
    minWidth: 38,
    alignItems: "center",
    justifyContent: "center",
  },
  mainFaceWrap: {
    width: MAIN_RING_BOX,
    height: MAIN_RING_BOX,
    alignItems: "center",
    justifyContent: "center",
    marginTop: -4,
  },
  mainRingSvg: {
    position: "absolute",
    left: 0,
    top: 0,
  },
  mainAvatarInner: {
    width: MAIN_FACE_SIZE,
    height: MAIN_FACE_SIZE,
    alignItems: "center",
    justifyContent: "center",
  },
  label: {
    fontSize: 11,
    lineHeight: 13,
    letterSpacing: 0,
  },
  badge: {
    position: "absolute",
    top: -4,
    left: 16,
    minWidth: 19,
    height: 19,
    paddingHorizontal: 5,
    borderRadius: 99,
    borderWidth: 1.5,
    backgroundColor: SUN,
    alignItems: "center",
    justifyContent: "center",
  },
  mainBadge: {
    position: "absolute",
    top: -6,
    left: 23,
    minWidth: 19,
    height: 19,
    paddingHorizontal: 5,
    borderRadius: 99,
    borderWidth: 1.5,
    backgroundColor: SUN,
    alignItems: "center",
    justifyContent: "center",
  },
  mainDot: {
    position: "absolute",
    top: -2,
    left: 28,
    width: 9,
    height: 9,
    borderRadius: 5,
  },
  badgeLabel: {
    color: SUN_INK,
    fontSize: 11,
    lineHeight: 13,
    fontWeight: "700",
    fontVariant: ["tabular-nums"],
  },
});
