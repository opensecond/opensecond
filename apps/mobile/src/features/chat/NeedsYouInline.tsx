import * as Haptics from "expo-haptics";
import { Alert, Pressable, StyleSheet, View } from "react-native";
import type { AgentRow, Approval } from "@/api";
import { decideOn } from "@/features/approvals/decision";
import { agentName, approveQuestion, decisionFailure, visible } from "@/features/approvals/model";
import { useDecision } from "@/features/approvals/useDecision";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import { approvalNeedsFullReview } from "./agentSurfaces";
import { chatInk } from "./chatCard";
import { warmAssistantSurface } from "./chatSurface";

export interface NeedsYouInlineProps {
  approval: Approval;
  agents?: readonly AgentRow[];
  /** Opens the whole request (money, credentials, files, or a tap on the card). */
  onReview: (id: number) => void;
}

/**
 * A request waiting on you, asked in the conversation above the composer as the frames ask a question: a reply bubble
 * with what it would do (a sun dot and who asks under it), a sun Approve and an outlined Reject, and "or reply to change
 * anything". Approve still asks once (as the request screen does) and sends the payload hash on screen; money,
 * credentials and files open the whole request instead. Answered, it folds to one row.
 */
export function NeedsYouInline({ approval, agents = [], onReview }: NeedsYouInlineProps) {
  const theme = useTheme();
  const { colors, warm } = theme;
  const ink = chatInk(theme);
  const decision = useDecision(approval.id);
  // Folded only once the server took the answer: a refused one (changed meanwhile, gone) stays open and says why.
  const answered = decision.data?.state === "approved" ? "approved" : decision.data?.state === "rejected" ? "rejected" : null;
  const failure = decision.isError ? decisionFailure(decision.error).message : null;
  const review = approvalNeedsFullReview(approval);
  const busy = decision.isPending;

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

  const approve = () => {
    if (review) {
      onReview(approval.id);
      return;
    }
    if (!decision.turn.take()) return;
    const { title, message } = approveQuestion(approval, [...agents]);
    Alert.alert(
      title,
      message,
      [
        { text: "Cancel", style: "cancel", onPress: () => decision.turn.release() },
        {
          text: "Approve",
          onPress: () => {
            inBackground(Haptics.notificationAsync(Haptics.NotificationFeedbackType.Success), "NeedsYouInline: haptics");
            decision.send(decideOn(approval, "approve"), true);
          },
        },
      ],
      { cancelable: true, onDismiss: () => decision.turn.release() },
    );
  };
  const reject = () => {
    decision.send(decideOn(approval, "reject"));
  };

  const who = agentName(approval, [...agents]);
  const context = [who, visible(approval.target)].filter(Boolean).join(" · ");

  return (
    <View testID="needs-you-card" style={[warmAssistantSurface(ink, false).surface, styles.card]}>
      <Pressable onPress={() => onReview(approval.id)} accessibilityRole="button" accessibilityHint="Opens the whole request">
        <Text numberOfLines={3} style={[styles.question, { color: colors.text }]}>
          {visible(approval.summary || approval.target)}
        </Text>
        {context ? (
          <View style={styles.context}>
            <View style={[styles.dot, { backgroundColor: warm.sun }]} />
            <Text numberOfLines={2} style={[styles.contextWords, { color: colors.textSecondary }]}>
              {context}
            </Text>
          </View>
        ) : null}
      </Pressable>
      {failure ? (
        <Text variant="footnote" tone="danger">
          {failure}
        </Text>
      ) : null}
      <View style={styles.ask}>
        <Pressable
          testID={review ? "needs-you-review" : "needs-you-approve"}
          disabled={busy}
          onPress={approve}
          accessibilityRole="button"
          accessibilityLabel={review ? "Review the request" : "Approve"}
          style={({ pressed }) => [styles.pill, { backgroundColor: pressed ? warm.sunPressed : warm.sun, opacity: busy ? 0.6 : 1 }]}
        >
          <Text style={[styles.pillWords, styles.strong, { color: warm.sunInk }]}>{review ? "Review" : "Yes, approve"}</Text>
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
      <Text style={[styles.hint, { color: colors.textTertiary }]}>or reply to change anything</Text>
    </View>
  );
}

const styles = StyleSheet.create({
  // The question bubble's own width: as wide as its words, up to 88% of the column.
  card: { maxWidth: "88%", gap: 0 },
  question: { fontSize: 16, lineHeight: 22.5 },
  context: { flexDirection: "row", alignItems: "center", gap: 6, marginTop: 4 },
  dot: { width: 6, height: 6, borderRadius: 3 },
  contextWords: { flexShrink: 1, fontSize: 13, lineHeight: 18 },
  ask: { flexDirection: "row", alignItems: "center", gap: 8, marginTop: 11 },
  pill: { height: 42, paddingHorizontal: 19, borderRadius: 999, alignItems: "center", justifyContent: "center" },
  outline: { borderWidth: 1 },
  pillWords: { fontSize: 15.5, lineHeight: 20, fontWeight: "500" },
  strong: { fontWeight: "600" },
  hint: { fontSize: 12.5, lineHeight: 16, marginTop: 8 },
  resolved: { flexDirection: "row", alignItems: "center", gap: 8, paddingHorizontal: 12, paddingVertical: 9, borderWidth: 1 },
  resolvedWords: { fontSize: 13.5, lineHeight: 18, fontWeight: "600" },
});
