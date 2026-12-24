import * as Clipboard from "expo-clipboard";
import * as Haptics from "expo-haptics";
import { useState } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import type { DecisionCardBlock } from "@/api";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";
import { Icon, Text } from "@/ui";
import { chatInk } from "./chatCard";
import { normalizeDecisionOptions, shouldShowDecisionQuestion } from "./decisionCards";

export interface InlineDecisionCardProps {
  block: DecisionCardBlock;
  messageText?: string;
  /** Fallback resolved signal when parent state knows the task is no longer waiting. */
  resolvedFallback?: boolean;
  onPick?: (block: DecisionCardBlock, choice: string) => Promise<void> | void;
}

/**
 * Interactive ask-linked decision option cards rendered directly inside the agent's message bubble.
 * Reads all option copy and live resolution state from the hydrated `DecisionCardBlock`.
 */
export function InlineDecisionCard({ block, messageText, resolvedFallback = false, onPick }: InlineDecisionCardProps) {
  const theme = useTheme();
  const { colors, warm, scheme } = theme;
  const dark = scheme === "dark";
  const ink = chatInk(theme);
  const [submitting, setSubmitting] = useState<string | null>(null);
  const [optimisticChoice, setOptimisticChoice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copiedDraft, setCopiedDraft] = useState(false);

  const options = normalizeDecisionOptions(block);
  const answeredChoice = optimisticChoice ?? block.answeredChoice ?? null;
  const isAnswered = block.state === "answered" || optimisticChoice !== null;
  const isResolved = isAnswered || block.state === "resolved" || resolvedFallback;
  const showQuestion = shouldShowDecisionQuestion(messageText, block.question);

  const sunSoft = dark ? "rgba(255, 184, 77, 0.14)" : "#FFF6E4";
  const sunLine = dark ? "rgba(255, 184, 77, 0.36)" : "rgba(224, 148, 30, 0.40)";
  const sunPill = dark ? "rgba(255, 184, 77, 0.20)" : "rgba(255, 184, 77, 0.24)";
  const sunText = dark ? "#FFD085" : "#8A5200";

  const handlePick = async (choice: string) => {
    if (isResolved || submitting !== null || !onPick) return;
    setError(null);
    setSubmitting(choice);
    setOptimisticChoice(choice);
    inBackground(Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Light), "InlineDecisionCard: haptics");
    try {
      await onPick(block, choice);
    } catch (err) {
      setOptimisticChoice(null);
      setError(err instanceof Error ? err.message : "Could not record your answer");
    } finally {
      setSubmitting(null);
    }
  };

  const handleCopyDraft = () => {
    if (!block.draft) return;
    inBackground(Clipboard.setStringAsync(block.draft), "InlineDecisionCard: copyDraft");
    setCopiedDraft(true);
    setTimeout(() => setCopiedDraft(false), 1800);
  };

  return (
    <View testID="inline-decision-card" style={styles.root}>
      {showQuestion ? (
        <Text style={[styles.question, { color: colors.text }]} selectable>
          {block.question}
        </Text>
      ) : null}

      {block.context?.trim() ? (
        <Text style={[styles.context, { color: colors.textSecondary }]} selectable>
          {block.context.trim()}
        </Text>
      ) : null}

      {block.brief && block.brief.length > 0 ? (
        <View style={styles.briefList}>
          {block.brief.map((item) => (
            <View key={item} style={styles.briefRow}>
              <Text style={[styles.briefBullet, { color: colors.textSecondary }]}>•</Text>
              <Text style={[styles.briefText, { color: colors.textSecondary }]} selectable>
                {item}
              </Text>
            </View>
          ))}
        </View>
      ) : null}

      {block.draft?.trim() ? (
        <View style={[styles.draftBox, { backgroundColor: ink.card2, borderColor: ink.line }]}>
          <View style={styles.draftHead}>
            <Text style={[styles.draftLabel, { color: colors.textTertiary }]}>Draft message</Text>
            <Pressable onPress={handleCopyDraft} accessibilityRole="button" hitSlop={8}>
              <Text style={[styles.draftCopy, { color: colors.textSecondary }]}>{copiedDraft ? "Copied" : "Copy"}</Text>
            </Pressable>
          </View>
          <Text style={[styles.draftText, { color: colors.text }]} selectable>
            {block.draft}
          </Text>
        </View>
      ) : null}

      {options.length > 0 ? (
        <View style={styles.options}>
          {options.map((opt, idx) => {
            const chosen = answeredChoice !== null && opt.choiceValue.toLowerCase() === answeredChoice.toLowerCase();
            const dimmed = isResolved && answeredChoice !== null && !chosen;
            const useRecommendedStyle = !isResolved && opt.recommended;
            const cardStyle = chosen
              ? { backgroundColor: warm.mintBg, borderColor: warm.mintLine, borderWidth: 1.5 }
              : useRecommendedStyle
                ? { backgroundColor: sunSoft, borderColor: sunLine, borderWidth: 1.5 }
                : { backgroundColor: ink.card2, borderColor: ink.line2, borderWidth: 1 };

            const content = (
              <>
                <View style={styles.topRow}>
                  <Text
                    style={[styles.optionTitle, { color: colors.text, fontWeight: useRecommendedStyle || chosen ? "700" : "600" }]}
                    numberOfLines={2}
                  >
                    {opt.title}
                  </Text>
                  {chosen ? (
                    <View style={[styles.statusBadge, { backgroundColor: warm.mintBg, borderColor: warm.mintLine }]}>
                      <Icon name="checkmark" size={11} color={warm.mintInk} weight="bold" />
                      <Text style={[styles.statusBadgeText, { color: warm.mintInk }]}>Chosen</Text>
                    </View>
                  ) : useRecommendedStyle ? (
                    <View style={[styles.recBadge, { backgroundColor: sunPill }]}>
                      <Text style={[styles.recBadgeText, { color: sunText }]}>Recommended</Text>
                    </View>
                  ) : !isResolved ? (
                    <View style={[styles.neutralCta, { backgroundColor: ink.card, borderColor: ink.line2 }]}>
                      <Text style={[styles.neutralCtaText, { color: colors.text }]}>{opt.ctaLabel}</Text>
                      <Icon name="chevron-forward" size={11} color={colors.text} weight="bold" />
                    </View>
                  ) : null}
                </View>

                {opt.subtitle ? <Text style={[styles.optionSubtitle, { color: colors.textSecondary }]}>{opt.subtitle}</Text> : null}

                {useRecommendedStyle ? (
                  <View style={[styles.recFooter, { borderTopColor: sunLine }]}>
                    <Text style={[styles.recFooterNote, { color: colors.textSecondary }]} numberOfLines={2}>
                      {opt.footerNote ?? ""}
                    </Text>
                    <View style={[styles.amberCta, { backgroundColor: warm.sun }]}>
                      <Text style={[styles.amberCtaText, { color: warm.sunInk }]}>{opt.ctaLabel}</Text>
                      <Icon name="chevron-forward" size={12} color={warm.sunInk} weight="bold" />
                    </View>
                  </View>
                ) : null}
              </>
            );

            if (isResolved || !onPick) {
              return (
                <View
                  key={`${opt.choiceValue}-${idx}`}
                  testID={`inline-decision-option-${idx}`}
                  accessibilityState={{ disabled: true, selected: chosen }}
                  style={[styles.optionCard, cardStyle, dimmed && styles.dimmed]}
                >
                  {content}
                </View>
              );
            }

            return (
              <Pressable
                key={`${opt.choiceValue}-${idx}`}
                testID={`inline-decision-option-${idx}`}
                disabled={submitting !== null}
                onPress={() => {
                  handlePick(opt.choiceValue).catch(() => undefined);
                }}
                accessibilityRole="button"
                accessibilityLabel={opt.recommended ? `${opt.title}, recommended. ${opt.ctaLabel}` : `${opt.title}. ${opt.ctaLabel}`}
                style={({ pressed }) => [styles.optionCard, cardStyle, pressed && styles.pressed, submitting !== null && styles.busy]}
              >
                {content}
              </Pressable>
            );
          })}
        </View>
      ) : null}

      {isAnswered && options.length === 0 && answeredChoice ? (
        <View testID="inline-decision-resolved" style={[styles.resolvedRow, { backgroundColor: warm.mintBg, borderColor: warm.mintLine }]}>
          <Icon name="checkmark" size={13} color={warm.mintInk} weight="bold" />
          <Text style={[styles.resolvedText, { color: warm.mintInk }]}>{`Chosen · ${answeredChoice}`}</Text>
        </View>
      ) : isResolved && !isAnswered ? (
        <View testID="inline-decision-resolved" style={[styles.resolvedRow, { backgroundColor: ink.card2, borderColor: ink.line }]}>
          <Text style={[styles.resolvedText, { color: colors.textSecondary }]}>Resolved</Text>
        </View>
      ) : null}

      {error ? (
        <Text testID="inline-decision-error" style={[styles.errorText, { color: colors.danger }]}>
          {error}
        </Text>
      ) : null}

      {!isResolved && options.length > 0 ? (
        <Text style={[styles.hint, { color: colors.textTertiary }]}>Tap an option or reply below</Text>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  root: {
    marginTop: 10,
    gap: 6,
  },
  question: {
    fontSize: 14,
    lineHeight: 20,
  },
  context: {
    fontSize: 12,
    lineHeight: 16.5,
  },
  briefList: {
    gap: 3,
    marginTop: 2,
  },
  briefRow: {
    flexDirection: "row",
    gap: 6,
  },
  briefBullet: {
    fontSize: 12,
    lineHeight: 17,
  },
  briefText: {
    flex: 1,
    fontSize: 12,
    lineHeight: 17,
  },
  draftBox: {
    borderWidth: 1,
    borderRadius: 12,
    paddingHorizontal: 10,
    paddingVertical: 8,
    gap: 4,
    marginTop: 2,
  },
  draftHead: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
  },
  draftLabel: {
    fontSize: 11,
    fontWeight: "600",
  },
  draftCopy: {
    fontSize: 11,
    fontWeight: "600",
  },
  draftText: {
    fontSize: 12.5,
    lineHeight: 18,
  },
  options: {
    marginTop: 4,
    gap: 8,
  },
  optionCard: {
    width: "100%",
    borderRadius: 14,
    paddingHorizontal: 12,
    paddingVertical: 11,
  },
  topRow: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 8,
  },
  optionTitle: {
    flex: 1,
    fontSize: 13,
    lineHeight: 17.5,
    letterSpacing: -0.2,
  },
  optionSubtitle: {
    fontSize: 12,
    lineHeight: 16.5,
    marginTop: 3,
    fontVariant: ["tabular-nums"],
  },
  recBadge: {
    borderRadius: 999,
    paddingHorizontal: 7,
    paddingVertical: 2,
  },
  recBadgeText: {
    fontSize: 10,
    lineHeight: 13,
    fontWeight: "700",
  },
  recFooter: {
    marginTop: 9,
    paddingTop: 8,
    borderTopWidth: 1,
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 8,
  },
  recFooterNote: {
    flex: 1,
    fontSize: 11,
    lineHeight: 14.5,
    fontWeight: "500",
  },
  amberCta: {
    height: 26,
    paddingLeft: 11,
    paddingRight: 9,
    borderRadius: 999,
    flexDirection: "row",
    alignItems: "center",
    gap: 2,
  },
  amberCtaText: {
    fontSize: 11.5,
    lineHeight: 14,
    fontWeight: "700",
  },
  neutralCta: {
    height: 25,
    paddingLeft: 10,
    paddingRight: 8,
    borderRadius: 999,
    borderWidth: 1,
    flexDirection: "row",
    alignItems: "center",
    gap: 2,
  },
  neutralCtaText: {
    fontSize: 11,
    lineHeight: 14,
    fontWeight: "600",
  },
  statusBadge: {
    borderRadius: 999,
    borderWidth: 1,
    paddingHorizontal: 8,
    paddingVertical: 2,
    flexDirection: "row",
    alignItems: "center",
    gap: 3,
  },
  statusBadgeText: {
    fontSize: 10.5,
    lineHeight: 13.5,
    fontWeight: "700",
  },
  resolvedRow: {
    marginTop: 4,
    borderRadius: 12,
    borderWidth: 1,
    paddingHorizontal: 10,
    paddingVertical: 7,
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
  },
  resolvedText: {
    fontSize: 12,
    lineHeight: 16,
    fontWeight: "600",
  },
  errorText: {
    fontSize: 12,
    lineHeight: 16,
    marginTop: 2,
  },
  hint: {
    fontSize: 11.5,
    lineHeight: 15,
    fontWeight: "500",
    marginTop: 4,
  },
  pressed: {
    transform: [{ scale: 0.99 }],
  },
  busy: {
    opacity: 0.7,
  },
  dimmed: {
    opacity: 0.48,
  },
});
