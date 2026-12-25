import { useEffect } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import Animated, {
  Easing,
  cancelAnimation,
  useAnimatedStyle,
  useReducedMotion,
  useSharedValue,
  withRepeat,
  withSequence,
  withSpring,
  withTiming,
} from "react-native-reanimated";
import Svg from "react-native-svg";
import { BOT_CAST, BOT_FACE_INK, BOT_VIEW_BOX } from "@opensecond/bot-icons";
import { MOTION, SPRING_PRESS, useTheme, type CastRole } from "@/theme";
import { CastFace } from "./TeammateAvatar";
import { Text } from "./Text";

export type MentionChipRole = CastRole | "human";
export type MentionPresence = "online" | "busy" | "waiting";
export type MentionChipSize = "inline" | "composer" | "header";

export interface MentionToneTokens {
  fill: string;
  userFill: string;
  hoverFill: string;
  border: string;
  borderStrong: string;
  ink: string;
}

export interface MentionPaletteEntry {
  disc: string;
  deep: string;
  light: MentionToneTokens;
  dark: MentionToneTokens;
}

/** Shared Warm Light & Evening Dark accent-tinted chip tokens (WCAG AA >= 4.5:1 ink contrast). */
export const MENTION_CHIP_PALETTE: Readonly<Record<MentionChipRole, MentionPaletteEntry>> = {
  lead: {
    disc: BOT_CAST.lead.disc,
    deep: BOT_CAST.lead.deep,
    light: {
      fill: "rgba(255,184,77,0.18)",
      userFill: "rgba(255,184,77,0.22)",
      hoverFill: "rgba(255,184,77,0.24)",
      border: "rgba(240,138,60,0.24)",
      borderStrong: "rgba(240,138,60,0.40)",
      ink: "#7A4600",
    },
    dark: {
      fill: "rgba(255,184,77,0.16)",
      userFill: "rgba(255,184,77,0.20)",
      hoverFill: "rgba(255,184,77,0.22)",
      border: "rgba(255,184,77,0.30)",
      borderStrong: "rgba(255,184,77,0.46)",
      ink: "#FFD58E",
    },
  },
  coder: {
    disc: BOT_CAST.coder.disc,
    deep: BOT_CAST.coder.deep,
    light: {
      fill: "rgba(124,196,248,0.20)",
      userFill: "rgba(124,196,248,0.24)",
      hoverFill: "rgba(124,196,248,0.26)",
      border: "rgba(63,143,219,0.24)",
      borderStrong: "rgba(63,143,219,0.40)",
      ink: "#15528A",
    },
    dark: {
      fill: "rgba(124,196,248,0.17)",
      userFill: "rgba(124,196,248,0.21)",
      hoverFill: "rgba(124,196,248,0.23)",
      border: "rgba(124,196,248,0.30)",
      borderStrong: "rgba(124,196,248,0.46)",
      ink: "#A8DBFC",
    },
  },
  scout: {
    disc: BOT_CAST.scout.disc,
    deep: BOT_CAST.scout.deep,
    light: {
      fill: "rgba(185,167,248,0.20)",
      userFill: "rgba(185,167,248,0.24)",
      hoverFill: "rgba(185,167,248,0.26)",
      border: "rgba(127,105,222,0.24)",
      borderStrong: "rgba(127,105,222,0.40)",
      ink: "#4A34A3",
    },
    dark: {
      fill: "rgba(185,167,248,0.18)",
      userFill: "rgba(185,167,248,0.22)",
      hoverFill: "rgba(185,167,248,0.24)",
      border: "rgba(185,167,248,0.30)",
      borderStrong: "rgba(185,167,248,0.46)",
      ink: "#D4C8FC",
    },
  },
  everyday: {
    disc: BOT_CAST.everyday.disc,
    deep: BOT_CAST.everyday.deep,
    light: {
      fill: "rgba(255,141,122,0.18)",
      userFill: "rgba(255,141,122,0.22)",
      hoverFill: "rgba(255,141,122,0.24)",
      border: "rgba(221,90,76,0.24)",
      borderStrong: "rgba(221,90,76,0.40)",
      ink: "#8F2F24",
    },
    dark: {
      fill: "rgba(255,141,122,0.17)",
      userFill: "rgba(255,141,122,0.21)",
      hoverFill: "rgba(255,141,122,0.23)",
      border: "rgba(255,141,122,0.30)",
      borderStrong: "rgba(255,141,122,0.46)",
      ink: "#FFB5A8",
    },
  },
  guard: {
    disc: BOT_CAST.guard.disc,
    deep: BOT_CAST.guard.deep,
    light: {
      fill: "rgba(127,217,174,0.20)",
      userFill: "rgba(127,217,174,0.24)",
      hoverFill: "rgba(127,217,174,0.26)",
      border: "rgba(54,169,122,0.24)",
      borderStrong: "rgba(54,169,122,0.40)",
      ink: "#145E3E",
    },
    dark: {
      fill: "rgba(127,217,174,0.17)",
      userFill: "rgba(127,217,174,0.21)",
      hoverFill: "rgba(127,217,174,0.23)",
      border: "rgba(127,217,174,0.30)",
      borderStrong: "rgba(127,217,174,0.46)",
      ink: "#A9EBD0",
    },
  },
  human: {
    disc: "#E7DFD1",
    deep: "#9A928B",
    light: {
      fill: "#F4EFE6",
      userFill: "#ECE5D8",
      hoverFill: "#EAE2D3",
      border: "rgba(154,146,139,0.28)",
      borderStrong: "rgba(154,146,139,0.44)",
      ink: "#1C1917",
    },
    dark: {
      fill: "#262420",
      userFill: "#302D28",
      hoverFill: "#33302B",
      border: "rgba(231,223,209,0.22)",
      borderStrong: "rgba(231,223,209,0.38)",
      ink: "#F7F4EE",
    },
  },
};

export const MENTION_TAG_COLORS: Readonly<Record<"light" | "dark", Readonly<Record<MentionChipRole, string>>>> = {
  dark: {
    lead: "#FFB84D",
    coder: "#7CC4F8",
    scout: "#B9A7F8",
    guard: "#7FD9AE",
    everyday: "#FF8D7A",
    human: "#A9CBF6",
  },
  light: {
    lead: "#8B4C04",
    coder: "#1E5296",
    scout: "#4A34A3",
    guard: "#15603C",
    everyday: "#8F2F24",
    human: "#1E5296",
  },
};

export function mentionTagColor(role: MentionChipRole, scheme: "light" | "dark"): string {
  return MENTION_TAG_COLORS[scheme][role];
}

export interface MentionMeta {
  id?: string;
  handle: string;
  name: string;
  role: MentionChipRole;
  presence?: MentionPresence;
  detail?: string;
  dmRoomId?: number | null;
}

const PRESENCE_LABEL: Readonly<Record<MentionPresence, string>> = {
  online: "online",
  busy: "busy",
  waiting: "waiting for you",
};

function presenceColor(presence: MentionPresence, scheme: "light" | "dark"): string {
  if (presence === "waiting") return "#FFB84D";
  if (presence === "busy") return scheme === "dark" ? "#7CC4F8" : "#2F7FCB";
  return scheme === "dark" ? "#7FD3A3" : "#1F7A4D";
}

export function mentionInitials(name: string): string {
  const clean = name.trim().replace(/^@/, "");
  const parts = clean.split(/[\s._-]+/).filter(Boolean);
  if (parts.length >= 2) return `${parts[0]![0] ?? ""}${parts[1]![0] ?? ""}`.toUpperCase();
  const letters = Array.from(clean);
  if (letters.length >= 2) return `${letters[0]}${letters[1]}`.toUpperCase();
  return (letters[0] ?? "?").toUpperCase();
}

function useSafeReducedMotion(): boolean {
  return useReducedMotion();
}

function BusyDot({ color, ringColor, reduced }: { color: string; ringColor: string; reduced: boolean }) {
  const opacity = useSharedValue(reduced ? 1 : 0.78);
  useEffect(() => {
    if (reduced || typeof withRepeat !== "function") {
      if (typeof cancelAnimation === "function") cancelAnimation(opacity);
      opacity.value = 1;
      return;
    }
    opacity.value = withRepeat(
      withSequence(
        withTiming(0.55, { duration: MOTION.ambientBreathe / 2, easing: Easing.inOut(Easing.sin) }),
        withTiming(1, { duration: MOTION.ambientBreathe / 2, easing: Easing.inOut(Easing.sin) }),
      ),
      -1,
      false,
    );
    return () => {
      if (typeof cancelAnimation === "function") cancelAnimation(opacity);
    };
  }, [opacity, reduced]);
  const style = useAnimatedStyle(() => ({ opacity: opacity.value }));
  return (
    <Animated.View testID="mention-presence-dot" style={[styles.presenceDot, { backgroundColor: color, borderColor: ringColor }, style]} />
  );
}

/** 16pt (or 20pt in MentionList) Eclipse-Cut cast avatar or human monogram with optional presence dot. */
export function MentionAvatar({
  role,
  name,
  size = 16,
  presence,
  cutoutColor,
}: {
  role: MentionChipRole;
  name: string;
  size?: number;
  presence?: MentionPresence;
  cutoutColor?: string;
}) {
  const theme = useTheme();
  const scheme: "light" | "dark" = theme.scheme === "dark" ? "dark" : "light";
  const reduced = useSafeReducedMotion();
  const entry = MENTION_CHIP_PALETTE[role];
  const ring = cutoutColor ?? (scheme === "dark" ? "#1A1917" : "#FFFFFF");
  const member = role === "human" ? null : BOT_CAST[role];
  const iconSize = Math.max(12, Math.round(size * 0.94));

  return (
    <View style={{ width: size, height: size, alignItems: "center", justifyContent: "center" }}>
      {role === "human" ? (
        <View
          style={[
            styles.avatarCircle,
            {
              width: size,
              height: size,
              borderRadius: size / 2,
              backgroundColor: scheme === "dark" ? "#34302A" : "#E7DFD1",
            },
          ]}
        >
          <Text
            style={{
              color: scheme === "dark" ? "#F7F4EE" : "#1C1917",
              fontSize: Math.max(7, Math.round(size * 0.44)),
              lineHeight: Math.max(9, Math.round(size * 0.56)),
              fontWeight: "600",
            }}
          >
            {mentionInitials(name)}
          </Text>
        </View>
      ) : (
        <View
          style={[
            styles.avatarCircle,
            {
              width: size,
              height: size,
              borderRadius: size / 2,
              backgroundColor: scheme === "dark" ? entry.dark.fill : entry.light.fill,
              overflow: "hidden",
            },
          ]}
        >
          <Svg width={iconSize} height={iconSize} viewBox={BOT_VIEW_BOX}>
            <CastFace role={role} ink={{ fill: member!.disc, deep: member!.deep, eye: BOT_FACE_INK, asleep: false }} centered={false} />
          </Svg>
        </View>
      )}
      {presence ? (
        presence === "busy" ? (
          <BusyDot color={presenceColor(presence, scheme)} ringColor={ring} reduced={reduced} />
        ) : (
          <View
            testID="mention-presence-dot"
            style={[styles.presenceDot, { backgroundColor: presenceColor(presence, scheme), borderColor: ring }]}
          />
        )
      ) : null}
    </View>
  );
}

export interface AgentMentionChipProps {
  name: string;
  role?: MentionChipRole;
  size?: MentionChipSize;
  presence?: MentionPresence;
  selected?: boolean;
  onUserBubble?: boolean;
  onPress?: () => void;
  onRemove?: () => void;
  testID?: string;
}

const HEIGHT_BY_SIZE: Readonly<Record<MentionChipSize, number>> = {
  inline: 22,
  composer: 26,
  header: 28,
};

/**
 * Unified Warm Agent Mention Chip for mobile (inline prose 22pt, composer 26pt, card header 28pt):
 * Eclipse-Cut 16pt avatar (or human monogram), WCAG AA tinted pill, optional presence dot, `×` clear, and
 * SPRING_PRESS 0.97 tap scale.
 */
export function AgentMentionChip({
  name,
  role = "lead",
  size = "inline",
  presence,
  selected = false,
  onUserBubble = false,
  onPress,
  onRemove,
  testID = "mention-chip",
}: AgentMentionChipProps) {
  const theme = useTheme();
  const scheme: "light" | "dark" = theme.scheme === "dark" ? "dark" : "light";
  const reduced = useSafeReducedMotion();
  const scale = useSharedValue(1);

  const displayName = name.trim().replace(/^@/, "");
  const entry = MENTION_CHIP_PALETTE[role];
  const tone = scheme === "dark" ? entry.dark : entry.light;
  const bg = onUserBubble ? tone.userFill : tone.fill;
  const border = selected || size === "composer" ? tone.borderStrong : tone.border;
  const height = HEIGHT_BY_SIZE[size];

  const animStyle = useAnimatedStyle(() => ({
    transform: [{ scale: scale.value }],
  }));

  const onPressIn = () => {
    if (reduced || typeof withSpring !== "function") return;
    scale.set(withSpring(0.97, SPRING_PRESS));
  };
  const onPressOut = () => {
    if (reduced || typeof withSpring !== "function") return;
    scale.set(withSpring(1, SPRING_PRESS));
  };

  const label = presence
    ? onPress
      ? `Open ${displayName} profile, ${PRESENCE_LABEL[presence]}`
      : `${displayName}, ${PRESENCE_LABEL[presence]}`
    : onPress
      ? `Open ${displayName} profile`
      : `@${displayName}`;

  const inner = (
    <Animated.View
      testID={onPress ? undefined : testID}
      style={[
        styles.chip,
        {
          height,
          backgroundColor: bg,
          borderColor: border,
          borderWidth: selected ? 1.5 : 1,
          paddingLeft: size === "inline" ? 3 : size === "composer" ? 4 : 5,
          paddingRight: size === "inline" ? 7 : size === "composer" ? 6 : 9,
          gap: size === "inline" ? 4 : size === "composer" ? 5 : 6,
        },
        animStyle,
      ]}
    >
      <MentionAvatar role={role} name={displayName} size={16} presence={presence} />
      <Text
        numberOfLines={1}
        style={{
          color: tone.ink,
          fontSize: size === "inline" ? 14 : 13,
          lineHeight: size === "inline" ? 16 : 16,
          fontWeight: size === "composer" ? "500" : "600",
          letterSpacing: -0.14,
        }}
      >
        {`@${displayName}`}
      </Text>
      {onRemove ? (
        <Pressable
          testID="composer-mention-chip-remove"
          onPress={onRemove}
          hitSlop={6}
          accessibilityRole="button"
          accessibilityLabel={`Remove @${displayName}`}
          style={({ pressed }) => [styles.removeBtn, { opacity: pressed ? 1 : 0.7 }]}
        >
          <Text style={{ color: tone.ink, fontSize: 13, lineHeight: 14, fontWeight: "600" }}>×</Text>
        </Pressable>
      ) : null}
    </Animated.View>
  );

  if (onPress) {
    return (
      <Pressable
        testID={testID}
        onPress={onPress}
        onPressIn={onPressIn}
        onPressOut={onPressOut}
        accessibilityRole="button"
        accessibilityLabel={label}
        style={styles.inlinePress}
      >
        {inner}
      </Pressable>
    );
  }

  return (
    <View accessible={Boolean(presence)} accessibilityLabel={presence ? label : undefined} style={styles.inlinePress}>
      {inner}
    </View>
  );
}

const styles = StyleSheet.create({
  inlinePress: {
    alignSelf: "flex-start",
    verticalAlign: "middle",
  },
  chip: {
    flexDirection: "row",
    alignItems: "center",
    borderRadius: 999,
  },
  avatarCircle: {
    alignItems: "center",
    justifyContent: "center",
  },
  presenceDot: {
    position: "absolute",
    right: -1,
    bottom: -1,
    width: 7,
    height: 7,
    borderRadius: 3.5,
    borderWidth: 1.5,
  },
  removeBtn: {
    width: 16,
    height: 16,
    borderRadius: 8,
    alignItems: "center",
    justifyContent: "center",
  },
});
