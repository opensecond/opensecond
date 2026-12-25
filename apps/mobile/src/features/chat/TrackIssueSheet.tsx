import { useEffect, useState } from "react";
import { ActivityIndicator, Modal, Pressable, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import type { ChatMsg, Issue, TaskStatus } from "@/api";
import { useTheme } from "@/theme";
import { Text } from "@/ui";
import { findLocalDuplicates } from "./issuesChannel";

export interface DuplicateCandidateView {
  id: number;
  key: string;
  title: string;
  status: TaskStatus;
}

export interface TrackIssueSheetProps {
  message: ChatMsg | null;
  spaceId: number | null;
  roomId: number;
  existingIssues: readonly Issue[] | undefined;
  checkDuplicate: (text: string, spaceId: number | null) => Promise<DuplicateCandidateView[]>;
  onTrack: (params: {
    messageId: number;
    text: string;
    spaceId: number | null;
    channelId: number;
    mergeIntoTaskId?: number;
    forceNew?: boolean;
  }) => Promise<void>;
  onClose: () => void;
}

/**
 * Sheet opened when holding a chat message to track it in `# issues`.
 * Runs a duplicate check first (server endpoint with local stem-overlap fallback) so the owner can
 * choose "Same thing" (merge) or "It is new" instead of creating duplicate tickets.
 */
export function TrackIssueSheet({ message, spaceId, roomId, existingIssues, checkDuplicate, onTrack, onClose }: TrackIssueSheetProps) {
  const { colors, warm } = useTheme();
  const insets = useSafeAreaInsets();
  const [checking, setChecking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [duplicate, setDuplicate] = useState<DuplicateCandidateView | null>(null);
  const [prevMsgId, setPrevMsgId] = useState<number | null>(message?.id ?? null);
  const messageId = message?.id ?? null;

  if (messageId !== prevMsgId) {
    setPrevMsgId(messageId);
    setDuplicate(null);
    setChecking(messageId !== null);
    setBusy(false);
    setError(null);
  }

  useEffect(() => {
    if (!message) return undefined;
    let cancelled = false;
    void checkDuplicate(message.text, spaceId)
      .then((matches) => {
        if (!cancelled) setDuplicate(matches[0] ?? null);
      })
      .catch(() => {
        if (!cancelled) {
          const fallback = findLocalDuplicates(message.text, existingIssues, spaceId)[0];
          setDuplicate(fallback ? { id: fallback.id, key: fallback.key, title: fallback.title, status: fallback.status } : null);
        }
      })
      .finally(() => {
        if (!cancelled) setChecking(false);
      });
    return () => {
      cancelled = true;
    };
  }, [message, spaceId, existingIssues, checkDuplicate]);

  if (!message) return null;

  const submit = async (opts: { mergeIntoTaskId?: number; forceNew?: boolean }) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await onTrack({
        messageId: message.id,
        text: message.text,
        spaceId,
        channelId: roomId,
        mergeIntoTaskId: opts.mergeIntoTaskId,
        forceNew: opts.forceNew,
      });
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not track this issue");
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal visible transparent animationType="slide" onRequestClose={onClose} statusBarTranslucent navigationBarTranslucent>
      <Pressable style={styles.backdrop} onPress={onClose} accessibilityRole="button" accessibilityLabel="Close" />
      <View
        testID="track-issue-sheet"
        style={[styles.sheet, { backgroundColor: colors.surface, paddingBottom: Math.max(insets.bottom + 14, 26) }]}
      >
        <Text numberOfLines={4} style={[styles.excerpt, { color: colors.text }]}>
          {message.text.trim()}
        </Text>
        {checking ? (
          <View style={styles.checking}>
            <ActivityIndicator color={colors.textSecondary} />
            <Text style={[styles.sub, { color: colors.textSecondary }]}>Checking open issues…</Text>
          </View>
        ) : duplicate ? (
          <View style={styles.dupBlock}>
            <View style={[styles.dupCard, { backgroundColor: colors.surfaceL2, borderColor: colors.borderDefault }]}>
              <Text style={[styles.dupKey, { color: warm.waitingInk }]}>{`Sounds like ${duplicate.key}`}</Text>
              <Text numberOfLines={2} style={[styles.dupTitle, { color: colors.text }]}>
                {duplicate.title}
              </Text>
            </View>
            <Pressable
              testID="track-dup-merge"
              disabled={busy}
              onPress={() => {
                void submit({ mergeIntoTaskId: duplicate.id }).catch(() => undefined);
              }}
              accessibilityRole="button"
              accessibilityLabel="Same thing"
              style={({ pressed }) => [styles.pill, { backgroundColor: pressed ? warm.sunPressed : warm.sun }, busy && styles.disabled]}
            >
              <Text style={[styles.pillText, { color: warm.sunInk }]}>Same thing</Text>
            </Pressable>
            <Pressable
              testID="track-dup-new"
              disabled={busy}
              onPress={() => {
                void submit({ forceNew: true }).catch(() => undefined);
              }}
              accessibilityRole="button"
              accessibilityLabel="It is new"
              style={({ pressed }) => [
                styles.pill,
                styles.outline,
                { backgroundColor: pressed ? colors.surfaceL3 : "transparent", borderColor: colors.borderDefault },
                busy && styles.disabled,
              ]}
            >
              <Text style={[styles.pillText, { color: colors.text }]}>It is new</Text>
            </Pressable>
          </View>
        ) : (
          <Pressable
            testID="track-issue-confirm"
            disabled={busy}
            onPress={() => {
              void submit({ forceNew: false }).catch(() => undefined);
            }}
            accessibilityRole="button"
            accessibilityLabel="Track it in # issues"
            style={({ pressed }) => [styles.pill, { backgroundColor: pressed ? warm.sunPressed : warm.sun }, busy && styles.disabled]}
          >
            <Text style={[styles.pillText, { color: warm.sunInk }]}>Track it in # issues</Text>
          </Pressable>
        )}
        {error ? <Text style={[styles.error, { color: colors.danger }]}>{error}</Text> : null}
        <Pressable
          testID="track-issue-cancel"
          disabled={busy}
          onPress={onClose}
          accessibilityRole="button"
          accessibilityLabel="Cancel"
          style={({ pressed }) => [
            styles.pill,
            styles.outline,
            { backgroundColor: pressed ? colors.surfaceL3 : "transparent", borderColor: colors.borderDefault },
          ]}
        >
          <Text style={[styles.pillText, { color: colors.text }]}>Cancel</Text>
        </Pressable>
      </View>
    </Modal>
  );
}

const styles = StyleSheet.create({
  backdrop: { flex: 1, backgroundColor: "rgba(0,0,0,0.45)" },
  sheet: { borderTopLeftRadius: 36, borderTopRightRadius: 36, paddingHorizontal: 20, paddingTop: 22, gap: 10 },
  excerpt: { fontSize: 17, lineHeight: 23, fontWeight: "500", paddingHorizontal: 4, marginBottom: 4 },
  checking: { flexDirection: "row", alignItems: "center", gap: 10, paddingVertical: 14, paddingHorizontal: 4 },
  sub: { fontSize: 15 },
  dupBlock: { gap: 10 },
  dupCard: { borderWidth: 1, borderRadius: 18, paddingHorizontal: 14, paddingVertical: 12, gap: 3 },
  dupKey: { fontSize: 13, fontWeight: "600" },
  dupTitle: { fontSize: 15.5, fontWeight: "600", lineHeight: 21 },
  pill: { height: 54, borderRadius: 999, alignItems: "center", justifyContent: "center", paddingHorizontal: 16 },
  outline: { borderWidth: 1 },
  pillText: { fontSize: 17, fontWeight: "600" },
  disabled: { opacity: 0.55 },
  error: { fontSize: 14, textAlign: "center" },
});
