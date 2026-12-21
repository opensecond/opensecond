import { Pressable, StyleSheet, View } from "react-native";
import type { RoomContextUsage } from "@/api";
import { useTheme } from "@/theme";
import { Icon, TeammateAvatar, Text, castRoleFor } from "@/ui";
import { chatCardSurface, chatInk, chatLift } from "./chatCard";
import { contextFacts, type ContextFile, type DiscussionLine } from "./threadsContext";

export interface ContextPanelProps {
  usage: RoomContextUsage | null | undefined;
  space?: string | null;
  agents?: readonly string[];
  /** The room's name, for "Pinned for …". */
  roomName?: string;
  /** What is pinned in the room, as chips; a tap jumps back to it. */
  pinned?: readonly { id: number; label: string }[];
  onJumpPinned?: (id: number) => void;
  /** The files sent in the conversation; a tap opens one. */
  files?: readonly ContextFile[];
  onOpenFile?: (file: ContextFile) => void;
  /** Two or more Agents talking here at once, each with its last words. */
  discussing?: readonly DiscussionLine[];
}

/**
 * What the conversation holds in mind, the Threads page's other side: what is pinned, the files in it, the Agents
 * discussing now, and how full its memory is.
 */
export function ContextPanel({
  usage,
  space,
  agents,
  roomName,
  pinned = [],
  onJumpPinned,
  files = [],
  onOpenFile,
  discussing = [],
}: ContextPanelProps) {
  const theme = useTheme();
  const { colors } = theme;
  const ink = chatInk(theme);
  const facts = contextFacts({ usage, space, agents });
  if (facts.length === 0 && pinned.length === 0 && files.length === 0 && discussing.length === 0) {
    return <Text tone="secondary">Nothing to show yet: it fills in as the conversation goes.</Text>;
  }
  return (
    <>
      {pinned.length > 0 ? (
        <>
          <Caption first>{roomName ? `Pinned for ${roomName}` : "Pinned here"}</Caption>
          <View testID="context-pinned" style={styles.chips}>
            {pinned.map((chip) => (
              <Pressable
                key={chip.id}
                onPress={onJumpPinned ? () => onJumpPinned(chip.id) : undefined}
                accessibilityRole="button"
                accessibilityLabel={`Pinned: ${chip.label}`}
                accessibilityHint="Shows it in the conversation"
                style={({ pressed }) => [styles.chip, { backgroundColor: ink.card2, borderColor: ink.line, opacity: pressed ? 0.7 : 1 }]}
              >
                <Icon name="pin-outline" size={13} color={colors.textSecondary} />
                <Text numberOfLines={1} style={[styles.chipWords, { color: colors.text }]}>
                  {chip.label}
                </Text>
              </Pressable>
            ))}
          </View>
        </>
      ) : null}
      {files.length > 0 ? (
        <>
          <Caption first={pinned.length === 0}>Files in this chat</Caption>
          <View testID="context-files" style={[chatCardSurface(theme, 18), styles.clip]}>
            {files.map((f, i) => (
              <Pressable
                key={f.key}
                onPress={onOpenFile ? () => onOpenFile(f) : undefined}
                accessibilityRole="button"
                accessibilityLabel={`${f.file.name}, ${f.line}`}
                style={({ pressed }) => [
                  styles.fileRow,
                  i > 0 && { borderTopWidth: 1, borderTopColor: ink.line },
                  pressed && { backgroundColor: ink.card2 },
                ]}
              >
                <View style={[styles.tile, { backgroundColor: ink.card2, borderColor: ink.line }]}>
                  <Icon
                    name={f.file.kind === "image" ? "image-outline" : f.file.kind === "video" ? "videocam-outline" : "document-outline"}
                    size={16}
                    color={colors.text}
                  />
                </View>
                <View style={styles.flex}>
                  <Text numberOfLines={1} style={[styles.fileName, { color: colors.text }]}>
                    {f.file.name}
                  </Text>
                  <Text numberOfLines={1} style={[styles.small, { color: colors.textSecondary }]}>
                    {f.line}
                  </Text>
                </View>
              </Pressable>
            ))}
          </View>
        </>
      ) : null}
      {discussing.length > 0 ? <Discussion lines={discussing} /> : null}
      {facts.length > 0 ? (
        <>
          <Caption first={pinned.length === 0 && files.length === 0 && discussing.length === 0}>In mind</Caption>
          <View style={[chatCardSurface(theme, 18), styles.clip]}>
            {facts.map((f, i) => (
              <View key={f.label} style={[styles.factRow, i > 0 && { borderTopWidth: 1, borderTopColor: ink.line }]}>
                <Text style={[styles.small, { color: colors.textSecondary }]}>{f.label}</Text>
                <Text style={[styles.fact, { color: colors.text }]}>{f.value}</Text>
              </View>
            ))}
          </View>
        </>
      ) : null}
    </>
  );
}

/** A section's small label in the sheet, sentence case and muted. */
function Caption({ children, first = false }: { children: string; first?: boolean }) {
  const { colors } = useTheme();
  return (
    <Text accessibilityRole="header" style={[styles.caption, { color: colors.textSecondary, marginTop: first ? 0 : 14 }]}>
      {children}
    </Text>
  );
}

/** "Agents discussing": each Agent talking here now, its face, its name and its last words, with a live dot. */
function Discussion({ lines }: { lines: readonly DiscussionLine[] }) {
  const theme = useTheme();
  const { colors, warm } = theme;
  return (
    <View testID="context-discussing" style={[chatCardSurface(theme, 22), chatLift(theme), styles.discussion]}>
      <View style={styles.discussionHead}>
        <Text style={[styles.discussionTitle, { color: colors.text }]}>Agents discussing</Text>
        <View style={styles.live}>
          <View style={[styles.dot, { backgroundColor: warm.okDot }]} />
          <Text style={[styles.liveWords, { color: colors.statusSuccess }]}>Live</Text>
        </View>
      </View>
      {lines.map((l) => (
        <View key={l.id} style={styles.said} accessible accessibilityLabel={`${l.name}: ${l.line}`}>
          <TeammateAvatar role={castRoleFor({ id: l.id, name: l.name, lead: l.id === "main" })} name={l.name} size={22} />
          <View style={styles.flex}>
            <Text style={[styles.who, { color: colors.textSecondary }]}>{l.name}</Text>
            <Text style={[styles.saidWords, { color: colors.text }]}>{l.line}</Text>
          </View>
        </View>
      ))}
    </View>
  );
}

const styles = StyleSheet.create({
  flex: { flex: 1, minWidth: 0 },
  caption: { fontSize: 13, lineHeight: 17, fontWeight: "600", marginHorizontal: 4, marginBottom: 8 },
  chips: { flexDirection: "row", flexWrap: "wrap", gap: 7 },
  chip: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    height: 32,
    maxWidth: "100%",
    borderRadius: 999,
    borderWidth: 1,
    paddingHorizontal: 12,
  },
  chipWords: { flexShrink: 1, fontSize: 13.5, lineHeight: 18, fontWeight: "500" },
  clip: { overflow: "hidden" },
  fileRow: { flexDirection: "row", alignItems: "center", gap: 11, minHeight: 50, paddingHorizontal: 12, paddingVertical: 8 },
  tile: { width: 30, height: 30, borderRadius: 9, borderWidth: 1, alignItems: "center", justifyContent: "center" },
  fileName: { fontSize: 14.5, lineHeight: 19, fontWeight: "600", letterSpacing: -0.26 },
  small: { fontSize: 13, lineHeight: 17 },
  factRow: { paddingHorizontal: 12, paddingVertical: 10, gap: 2 },
  fact: { fontSize: 14.5, lineHeight: 19 },
  discussion: { marginTop: 14, padding: 13, gap: 10 },
  discussionHead: { flexDirection: "row", alignItems: "center", gap: 8 },
  discussionTitle: { flex: 1, fontSize: 14.5, lineHeight: 19, fontWeight: "600" },
  live: { flexDirection: "row", alignItems: "center", gap: 5 },
  liveWords: { fontSize: 12, lineHeight: 16, fontWeight: "600" },
  dot: { width: 6, height: 6, borderRadius: 3 },
  said: { flexDirection: "row", gap: 9, alignItems: "flex-start" },
  who: { fontSize: 12.5, lineHeight: 16, fontWeight: "600" },
  saidWords: { fontSize: 13.5, lineHeight: 19 },
});
