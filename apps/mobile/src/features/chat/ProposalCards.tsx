import { useNavigation } from "@react-navigation/native";
import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ActivityIndicator, Pressable, StyleSheet, View } from "react-native";
import type { TaskProposal } from "@/api";
import { inBackground } from "@/log";
import { openTask, resolveThreadRoom } from "@/navigation/openTask";
import { api, prefsStore } from "@/services";
import { useOpenSecondState } from "@/state/queries";
import { queryKeys } from "@/state/query";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import { chatCardSurface, chatInk, chatLift } from "./chatCard";
import { proposalLabel, proposalLine, proposalSubtitle } from "./proposals";

type Action = "start" | "dismiss";

export interface ProposalCardsProps {
  room: number;
  proposals: readonly TaskProposal[];
  onOpenThread?: (room: number) => void;
}

/**
 * The tasks the assistant proposed under an answer, as the frames' in-chat choice card: a tile, the title and what it
 * would make, a sun Waiting pill while it waits on your yes, its scope in a quoted box, then an outlined Not now and a
 * sun Start. Start morphs it in place into "Started · View thread"; Not now folds it to a muted "Skipped" line.
 */
export function ProposalCards({ room, proposals, onOpenThread }: ProposalCardsProps) {
  const theme = useTheme();
  const { colors, warm } = theme;
  const ink = chatInk(theme);
  const client = useQueryClient();
  const navigation = useNavigation();
  const state = useOpenSecondState();
  const [settled, setSettled] = useState<Record<number, TaskProposal>>({});
  const [busy, setBusy] = useState<{ id: number; action: Action } | null>(null);

  const settle = (proposal: TaskProposal, action: Action) => {
    if (busy) return;
    setBusy({ id: proposal.id, action });
    api.chat
      .settleProposal(room, proposal.id, action)
      .then((reply) => {
        setSettled((cur) => ({ ...cur, [proposal.id]: reply.proposal }));
        inBackground(client.invalidateQueries({ queryKey: queryKeys.allStates }), "ProposalCards: invalidateQueries");
      })
      .catch(() => undefined)
      .finally(() => setBusy(null));
  };

  return (
    <View style={styles.column}>
      {proposals.map((given) => {
        const p = settled[given.id] ?? given;
        if (p.state === "dismissed") {
          return (
            <Text key={p.id} testID={`proposal-${p.id}`} variant="footnote" tone="tertiary" numberOfLines={1}>
              {`Skipped · ${p.title}`}
            </Text>
          );
        }
        const thread = p.threadRoom;
        const waiting = p.state !== "started";
        const line = proposalLine(p);
        return (
          <View
            key={p.id}
            testID={`proposal-${p.id}`}
            accessibilityLabel={`${proposalLabel(p).toLowerCase()}: ${p.title}`}
            style={[chatCardSurface(theme, 24), chatLift(theme), styles.card]}
          >
            <View style={styles.head}>
              <View style={[styles.tile, { backgroundColor: ink.card, borderColor: ink.line }]}>
                <Icon name={p.kind === "routine" ? "time-outline" : "chatbubbles-outline"} size={19} color={colors.text} />
              </View>
              <View style={styles.headText}>
                <Text numberOfLines={2} style={[styles.title, { color: colors.text }]}>
                  {p.title}
                </Text>
                <Text numberOfLines={1} style={[styles.sub, { color: colors.textSecondary }]}>
                  {proposalSubtitle(p)}
                </Text>
              </View>
              {waiting ? (
                <View
                  testID={`proposal-waiting-${p.id}`}
                  style={[styles.waiting, { backgroundColor: warm.sunFill, borderColor: warm.sunLine }]}
                >
                  <View style={[styles.dot, { backgroundColor: warm.sun }]} />
                  <Text style={[styles.waitingWords, { color: warm.waitingInk }]}>Waiting</Text>
                </View>
              ) : null}
            </View>
            {line && line !== p.title ? (
              <View style={[styles.quote, { backgroundColor: ink.card2, borderColor: ink.line }]}>
                <Text numberOfLines={3} style={[styles.quoteWords, { color: colors.textSecondary }]}>
                  {line}
                </Text>
              </View>
            ) : null}
            {p.state === "started" ? (
              <Pressable
                testID={`proposal-view-${p.id}`}
                disabled={typeof thread !== "number" && typeof p.taskId !== "number"}
                onPress={() => {
                  if (typeof thread === "number" && onOpenThread) {
                    onOpenThread(thread);
                    return;
                  }
                  if (typeof p.taskId === "number") {
                    const currentRoom = prefsStore.getState().room;
                    const resolved = typeof thread === "number" ? thread : resolveThreadRoom(state.data, p.taskId);
                    openTask(
                      navigation,
                      prefsStore.getState().setRoom,
                      p.taskId,
                      resolved,
                      resolved !== currentRoom ? { push: true } : undefined,
                    );
                  } else if (typeof thread === "number") {
                    onOpenThread?.(thread);
                  }
                }}
                accessibilityRole="button"
                accessibilityHint="Opens this thread"
                style={({ pressed }) => [styles.row, styles.started, { opacity: pressed ? 0.7 : 1 }]}
              >
                <Icon name="checkmark" size={14} color={colors.done} />
                <Text variant="footnote" tone="secondary">
                  Started ·
                </Text>
                <Text variant="footnote" weight="600">
                  View thread
                </Text>
                <Icon name="arrow-forward" size={13} color={colors.text} />
              </Pressable>
            ) : (
              <View style={[styles.row, styles.actions]}>
                <Pressable
                  testID={`proposal-dismiss-${p.id}`}
                  disabled={busy?.id === p.id}
                  onPress={() => settle(p, "dismiss")}
                  accessibilityRole="button"
                  accessibilityLabel="Not now"
                  style={({ pressed }) => [
                    styles.button,
                    styles.outline,
                    { borderColor: ink.line2, opacity: pressed || busy?.id === p.id ? 0.6 : 1 },
                  ]}
                >
                  <Text style={[styles.buttonWords, { color: colors.text }]}>Not now</Text>
                </Pressable>
                <Pressable
                  testID={`proposal-start-${p.id}`}
                  disabled={busy !== null}
                  onPress={() => settle(p, "start")}
                  accessibilityRole="button"
                  accessibilityLabel="Start"
                  accessibilityState={{ busy: busy?.id === p.id && busy.action === "start" }}
                  style={({ pressed }) => [styles.button, styles.grow, { backgroundColor: pressed ? warm.sunPressed : warm.sun }]}
                >
                  {busy?.id === p.id && busy.action === "start" ? (
                    <ActivityIndicator color={warm.sunInk} />
                  ) : (
                    <Text style={[styles.buttonWords, { color: warm.sunInk }]}>Start</Text>
                  )}
                </Pressable>
              </View>
            )}
          </View>
        );
      })}
    </View>
  );
}

const styles = StyleSheet.create({
  column: { alignSelf: "stretch", gap: 10 },
  card: { padding: 14 },
  head: { flexDirection: "row", alignItems: "center", gap: 11 },
  tile: { width: 36, height: 36, borderRadius: 11, borderWidth: 1, alignItems: "center", justifyContent: "center" },
  headText: { flex: 1, minWidth: 0 },
  title: { fontSize: 15.5, lineHeight: 20, fontWeight: "600", letterSpacing: -0.28 },
  sub: { fontSize: 12.5, lineHeight: 17 },
  waiting: { flexDirection: "row", alignItems: "center", gap: 6, height: 24, borderRadius: 999, borderWidth: 1, paddingHorizontal: 9 },
  dot: { width: 6, height: 6, borderRadius: 3 },
  waitingWords: { fontSize: 12, lineHeight: 16, fontWeight: "600" },
  quote: { marginTop: 11, borderRadius: 14, borderWidth: 1, paddingHorizontal: 12, paddingVertical: 9 },
  quoteWords: { fontSize: 13, lineHeight: 18 },
  row: { flexDirection: "row", alignItems: "center" },
  started: { gap: 4, paddingTop: 11 },
  actions: { gap: 8, marginTop: 11 },
  button: { height: 44, borderRadius: 999, paddingHorizontal: 18, alignItems: "center", justifyContent: "center" },
  outline: { borderWidth: 1 },
  grow: { flex: 1 },
  buttonWords: { fontSize: 15, lineHeight: 20, fontWeight: "600" },
});
