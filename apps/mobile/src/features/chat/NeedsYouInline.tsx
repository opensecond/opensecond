import * as Haptics from "expo-haptics";
import { useCallback, useEffect, useRef, useState } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import type { AgentRow, Approval } from "@/api";
import { decideOn } from "@/features/approvals/decision";
import { agentName, decisionFailure, visible } from "@/features/approvals/model";
import { useDecision } from "@/features/approvals/useDecision";
import { HoldToConfirmButton } from "@/features/needsYou/HoldToConfirmButton";
import { MintUndoStrip, UNDO_WINDOW_MS } from "@/features/needsYou/MintUndoStrip";
import { NeedsYouHeader } from "@/features/needsYou/NeedsYouHeader";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import { castRoleFor } from "@/ui/cast";
import { approvalNeedsFullReview } from "./agentSurfaces";
import { chatInk } from "./chatCard";
import { warmAssistantSurface } from "./chatSurface";

export interface NeedsYouInlineProps {
  approval: Approval;
  agents?: readonly AgentRow[];
  /** Opens the whole request (money, credentials, files, or a tap on the card header). */
  onReview: (id: number) => void;
}

/**
 * Unified inline Needs You card above the mobile composer: agent mention chip + live "Waiting N min" badge.
 * Tier 1/2 uses 1-tap sun Approve -> 5s mint Undo strip (no blocking Alert.alert).
 * Tier 3 (payments, credentials, secrets, account security, attached files) uses deliberate 1.2s HoldToConfirmButton.
 */
export function NeedsYouInline({ approval, agents = [], onReview }: NeedsYouInlineProps) {
  const theme = useTheme();
  const { colors, warm } = theme;
  const ink = chatInk(theme);
  const decision = useDecision(approval.id);
  const [undoRemaining, setUndoRemaining] = useState<number | null>(null);
  const timersRef = useRef<{ timeout: ReturnType<typeof setTimeout>; interval: ReturnType<typeof setInterval> } | null>(null);

  const clearTimers = useCallback(() => {
    if (!timersRef.current) return;
    clearTimeout(timersRef.current.timeout);
    clearInterval(timersRef.current.interval);
    timersRef.current = null;
  }, []);

  useEffect(() => () => clearTimers(), [clearTimers]);

  // Folded only once the server took the answer: a refused one (changed meanwhile, gone) stays open and says why.
  const answered = decision.data?.state === "approved" ? "approved" : decision.data?.state === "rejected" ? "rejected" : null;
  const failure = decision.isError ? decisionFailure(decision.error).message : null;
  const isTier3 = approvalNeedsFullReview(approval);
  const busy = decision.isPending;

  const commitApprove = useCallback(() => {
    clearTimers();
    setUndoRemaining(null);
    decision.send(decideOn(approval, "approve"), true);
  }, [approval, clearTimers, decision]);

  const cancelUndo = useCallback(() => {
    clearTimers();
    setUndoRemaining(null);
    decision.turn.release();
  }, [clearTimers, decision.turn]);

  if (answered) {
    const yes = answered === "approved";
    return (
      <View
        testID="needs-you-resolved"
        style={[
          styles.resolved,
          { backgroundColor: yes ? warm.mintBg : ink.card2, borderColor: yes ? warm.mintLine : ink.line, borderRadius: 14 },
        ]}
      >
        <Icon name={yes ? "checkmark" : "close"} size={15} color={yes ? warm.mintInk : colors.textTertiary} weight="bold" />
        <Text style={[styles.resolvedWords, { color: yes ? warm.mintInk : colors.textSecondary }]}>
          {yes ? "Approved · just now" : "Rejected · just now"}
        </Text>
      </View>
    );
  }

  if (undoRemaining !== null) {
    return (
      <MintUndoStrip
        label={`Approved · ${visible(approval.summary || approval.target)}`}
        remainingSec={undoRemaining}
        onUndo={cancelUndo}
        testID="needs-you-undo-strip"
      />
    );
  }

  const approve = () => {
    if (isTier3) return;
    if (!decision.turn.take()) return;
    inBackground(Haptics.notificationAsync(Haptics.NotificationFeedbackType.Success), "NeedsYouInline: haptics");
    clearTimers();
    const startedAt = Date.now();
    setUndoRemaining(UNDO_WINDOW_MS / 1000);
    const interval = setInterval(() => {
      const left = Math.max(0, (UNDO_WINDOW_MS - (Date.now() - startedAt)) / 1000);
      setUndoRemaining(left);
    }, 250);
    const timeout = setTimeout(commitApprove, UNDO_WINDOW_MS);
    timersRef.current = { timeout, interval };
  };

  const holdConfirm = () => {
    if (!decision.turn.take()) return;
    inBackground(Haptics.notificationAsync(Haptics.NotificationFeedbackType.Success), "NeedsYouInline: haptics");
    decision.send(decideOn(approval, "approve"), true);
  };

  const reject = () => {
    decision.send(decideOn(approval, "reject"));
  };

  const who = agentName(approval, [...agents]);
  const role = castRoleFor({ id: approval.agent, name: who });

  return (
    <View testID="needs-you-card" style={[warmAssistantSurface(ink, false).surface, styles.card]}>
      <Pressable onPress={() => onReview(approval.id)} accessibilityRole="button" accessibilityHint="Opens the whole request">
        <NeedsYouHeader agentName={who} role={role} context={visible(approval.target)} askedAt={approval.createdAt} />
        <Text numberOfLines={3} style={[styles.question, { color: colors.text }]}>
          {visible(approval.summary || approval.target)}
        </Text>
      </Pressable>
      {failure ? (
        <Text variant="footnote" tone="danger">
          {failure}
        </Text>
      ) : null}
      {isTier3 ? (
        <View style={styles.holdWrap}>
          <HoldToConfirmButton
            testID="needs-you-hold-approve"
            label="Hold to approve"
            hint="High-stakes action — press and hold 1.2s"
            loading={busy}
            onConfirm={holdConfirm}
          />
          <Pressable
            testID="needs-you-reject"
            disabled={busy}
            onPress={reject}
            accessibilityRole="button"
            accessibilityLabel="Reject"
            style={({ pressed }) => [styles.rejectLink, { opacity: pressed || busy ? 0.6 : 1 }]}
          >
            <Text style={[styles.rejectLinkWords, { color: colors.textSecondary }]}>Reject</Text>
          </Pressable>
        </View>
      ) : (
        <View style={styles.ask}>
          <Pressable
            testID="needs-you-approve"
            disabled={busy}
            onPress={approve}
            accessibilityRole="button"
            accessibilityLabel="Approve"
            style={({ pressed }) => [styles.pill, { backgroundColor: pressed ? warm.sunPressed : warm.sun, opacity: busy ? 0.6 : 1 }]}
          >
            <Text style={[styles.pillWords, styles.strong, { color: warm.sunInk }]}>Yes, approve</Text>
          </Pressable>
          <Pressable
            testID="needs-you-reject"
            disabled={busy}
            onPress={reject}
            accessibilityRole="button"
            accessibilityLabel="Reject"
            style={({ pressed }) => [styles.pill, styles.outline, { borderColor: ink.line2, opacity: pressed || busy ? 0.6 : 1 }]}
          >
            <Text style={[styles.pillWords, { color: colors.text }]}>Reject</Text>
          </Pressable>
        </View>
      )}
      <Text style={[styles.hint, { color: colors.textTertiary }]}>or reply to change anything</Text>
    </View>
  );
}

const styles = StyleSheet.create({
  card: { maxWidth: "92%", gap: 0 },
  question: { fontSize: 16, lineHeight: 22.5, marginTop: 8 },
  holdWrap: { marginTop: 12, gap: 6 },
  rejectLink: { alignSelf: "center", minHeight: 36, paddingHorizontal: 14, justifyContent: "center" },
  rejectLinkWords: { fontSize: 14, fontWeight: "500" },
  ask: { flexDirection: "row", alignItems: "center", gap: 8, marginTop: 11 },
  pill: { height: 42, paddingHorizontal: 19, borderRadius: 999, alignItems: "center", justifyContent: "center" },
  outline: { borderWidth: 1 },
  pillWords: { fontSize: 15.5, lineHeight: 20, fontWeight: "500" },
  strong: { fontWeight: "600" },
  hint: { fontSize: 12.5, lineHeight: 16, marginTop: 8 },
  resolved: { flexDirection: "row", alignItems: "center", gap: 8, paddingHorizontal: 12, paddingVertical: 9, borderWidth: 1 },
  resolvedWords: { fontSize: 13.5, lineHeight: 18, fontWeight: "600" },
});
