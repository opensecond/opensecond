import { Pressable, StyleSheet, View } from "react-native";
import { useTheme, type CastRole } from "@/theme";
import { Text } from "./Text";

export type MentionChipRole = CastRole | "human";
export type MentionPresence = "online" | "idle" | "busy" | "waiting" | "off";
export type MentionChipSize = "inline" | "composer" | "header";

export interface MentionMeta {
  readonly id?: string;
  readonly name: string;
  readonly handle: string;
  readonly role: MentionChipRole;
  readonly presence?: MentionPresence;
  readonly detail?: string | null;
  readonly dmRoomId?: number | null;
}

export interface MentionToneTokens {
  readonly bg: string;
  readonly bgPressed: string;
  readonly text: string;
  readonly dot: string;
}

export const MENTION_TAG_COLORS: Readonly<Record<"light" | "dark", Readonly<Record<MentionChipRole, MentionToneTokens>>>> = {
  light: {
    lead: { bg: "rgba(255, 184, 77, 0.22)", bgPressed: "rgba(255, 184, 77, 0.34)", text: "#8B4C04", dot: "#D98A1A" },
    coder: { bg: "rgba(124, 196, 248, 0.22)", bgPressed: "rgba(124, 196, 248, 0.34)", text: "#1E5296", dot: "#3F8FDB" },
    scout: { bg: "rgba(185, 167, 248, 0.22)", bgPressed: "rgba(185, 167, 248, 0.34)", text: "#4A34A3", dot: "#7F69DE" },
    everyday: { bg: "rgba(255, 141, 122, 0.22)", bgPressed: "rgba(255, 141, 122, 0.34)", text: "#8F2F24", dot: "#DD5A4C" },
    guard: { bg: "rgba(127, 217, 174, 0.22)", bgPressed: "rgba(127, 217, 174, 0.34)", text: "#15603C", dot: "#36A97A" },
    human: { bg: "rgba(30, 82, 150, 0.14)", bgPressed: "rgba(30, 82, 150, 0.22)", text: "#1E5296", dot: "#645B50" },
  },
  dark: {
    lead: { bg: "rgba(255, 184, 77, 0.18)", bgPressed: "rgba(255, 184, 77, 0.28)", text: "#FFB84D", dot: "#FFB84D" },
    coder: { bg: "rgba(124, 196, 248, 0.18)", bgPressed: "rgba(124, 196, 248, 0.28)", text: "#7CC4F8", dot: "#7CC4F8" },
    scout: { bg: "rgba(185, 167, 248, 0.18)", bgPressed: "rgba(185, 167, 248, 0.28)", text: "#B9A7F8", dot: "#B9A7F8" },
    everyday: { bg: "rgba(255, 141, 122, 0.18)", bgPressed: "rgba(255, 141, 122, 0.28)", text: "#FF8D7A", dot: "#FF8D7A" },
    guard: { bg: "rgba(127, 217, 174, 0.18)", bgPressed: "rgba(127, 217, 174, 0.28)", text: "#7FD9AE", dot: "#7FD9AE" },
    human: { bg: "rgba(169, 203, 246, 0.14)", bgPressed: "rgba(169, 203, 246, 0.22)", text: "#A9CBF6", dot: "#7BAEEB" },
  },
};

export function mentionToneOf(role: MentionChipRole, scheme: "light" | "dark", onUserBubble = false): MentionToneTokens {
  const base = MENTION_TAG_COLORS[scheme][role] ?? MENTION_TAG_COLORS[scheme].lead;
  if (!onUserBubble) return base;
  return { ...base, bg: base.bgPressed };
}

export function mentionTagColor(role: MentionChipRole, scheme: "light" | "dark", onUserBubble = false): string {
  return mentionToneOf(role, scheme, onUserBubble).text;
}

export function mentionInitials(name: string): string {
  const words = name
    .trim()
    .split(/[\s_-]+/)
    .filter(Boolean);
  if (words.length === 0) return "?";
  if (words.length === 1) return [...words[0]!][0]?.toUpperCase() || "?";
  return `${[...words[0]!][0] ?? ""}${[...words[1]!][0] ?? ""}`.toUpperCase() || "?";
}

export interface MentionAvatarProps {
  readonly name: string;
  readonly role: MentionChipRole;
  readonly size?: number;
  readonly presence?: MentionPresence;
}

/** Lightweight neutral circular monogram badge for inline mentions and headers (zero bot-icon imports). */
export function MentionAvatar({ name, role, size = 18 }: MentionAvatarProps) {
  const { scheme } = useTheme();
  const tone = mentionToneOf(role, scheme);
  const initials = mentionInitials(name);
  const fontSize = Math.max(8, Math.round(size * (initials.length > 1 ? 0.42 : 0.5)));
  return (
    <View
      style={[
        styles.avatar,
        {
          width: size,
          height: size,
          borderRadius: size / 2,
          backgroundColor: tone.dot,
        },
      ]}
    >
      <Text allowFontScaling={false} style={{ color: "#1C1712", fontSize, lineHeight: size, fontWeight: "700" }}>
        {initials}
      </Text>
    </View>
  );
}

export interface AgentMentionChipProps {
  readonly name: string;
  readonly role?: MentionChipRole;
  readonly size?: MentionChipSize;
  readonly presence?: MentionPresence;
  readonly onUserBubble?: boolean;
  readonly onPress?: () => void;
  readonly onRemove?: () => void;
  readonly testID?: string;
}

/** Lightweight neutral Core pill chip for attribution and Needs You headers (zero bot-icon imports). */
export function AgentMentionChip({
  name,
  role = "lead",
  size = "inline",
  presence = "idle",
  onUserBubble = false,
  onPress,
  testID,
}: AgentMentionChipProps) {
  const { scheme, warm } = useTheme();
  const tone = mentionToneOf(role, scheme, onUserBubble);
  const avatarSize = size === "header" ? 18 : 16;
  const content = (
    <View testID={testID} style={[styles.chip, size === "header" ? styles.chipHeader : styles.chipInline, { backgroundColor: tone.bg }]}>
      <MentionAvatar name={name} role={role} size={avatarSize} />
      <Text numberOfLines={1} style={[styles.label, { color: tone.text }]}>
        {`@${name}`}
      </Text>
      {presence === "waiting" ? <View style={[styles.presenceDot, { backgroundColor: warm.sun }]} /> : null}
    </View>
  );
  if (!onPress) return content;
  return (
    <Pressable onPress={onPress} accessibilityRole="button" accessibilityLabel={name}>
      {content}
    </Pressable>
  );
}

const styles = StyleSheet.create({
  chip: {
    flexDirection: "row",
    alignItems: "center",
    borderRadius: 999,
    gap: 5,
    alignSelf: "flex-start",
  },
  chipInline: {
    height: 22,
    paddingLeft: 3,
    paddingRight: 8,
  },
  chipHeader: {
    height: 26,
    paddingLeft: 4,
    paddingRight: 9,
  },
  avatar: {
    alignItems: "center",
    justifyContent: "center",
  },
  label: {
    fontSize: 12.5,
    lineHeight: 16,
    fontWeight: "600",
  },
  presenceDot: {
    width: 6,
    height: 6,
    borderRadius: 3,
  },
});
