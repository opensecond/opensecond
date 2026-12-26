// License: PolyForm-Noncommercial-1.0.0

import {
  PR5_BOARD_STAGES,
  PR5_EMPTY_STAGE_COPY,
  PR5_STAGE_LABELS,
  type Pr5BoardCardView,
  type Pr5BoardStage,
} from "@opensecond/client-sync/workItemPresentation";
import { useState } from "react";
import { Pressable, RefreshControl, ScrollView, StyleSheet, View } from "react-native";
import { useTheme } from "@/theme";
import { Icon, TeammateAvatar, Text, castRoleFor } from "@/ui";
import { useIssuesBoard } from "./useWorkItems";
import { WorkItemGlyph } from "./WorkItemGlyph";

export interface IssuesBoardViewProps {
  roomId: number;
  spaceId: number | null;
  topInset: number;
  bottomInset: number;
  onOpenIssue: (threadId: number, key: string, title: string) => void;
  onOpenOlderIssues: () => void;
}

/**
 * Mobile Issues PR 5 Board view matching Doop `pufMUVMvao` / `kEbCm_xTvd` / `3SmQRHIdW6`.
 * - Top amber `"N need you"` card when items need the owner.
 * - 4-stage pill segmented control (`To do`, `Working`, `In review`, `Done`, real live counts, NO Backlog).
 * - Zero drag-and-drop; zero PR numbers, CI counts, GitHub or build labels.
 * - Ends `Done` with `"Find older or cancelled"`.
 */
export function IssuesBoardView({ roomId, spaceId, topInset, bottomInset, onOpenIssue, onOpenOlderIssues }: IssuesBoardViewProps) {
  const { scheme, colors, warm } = useTheme();
  const [stage, setStage] = useState<Pr5BoardStage>("working");
  const { counts, cardsByStage, needsBannerItems, isLoading, isFetching, refetch } = useIssuesBoard(spaceId, roomId);

  const stageCounts: Record<Pr5BoardStage, number> = {
    todo: counts.todo,
    working: counts.working,
    in_review: counts.inReview,
    done: counts.done,
  };
  const cards = cardsByStage[stage];

  const sunColor = warm.chipSelectedInk;
  const needBg = scheme === "dark" ? colors.statusWarningBg : warm.sunFill;
  const needLine = warm.sunLine;

  return (
    <ScrollView
      testID="mobile-issues-board"
      style={{ flex: 1, backgroundColor: colors.background }}
      contentContainerStyle={{
        paddingTop: topInset,
        paddingBottom: bottomInset + 20,
        paddingHorizontal: 18,
      }}
      refreshControl={<RefreshControl refreshing={isFetching && !isLoading} onRefresh={refetch} tintColor={colors.textTertiary} />}
    >
      {needsBannerItems.length > 0 && (
        <View testID="mobile-issues-needs-banner" style={[styles.needsCard, { backgroundColor: needBg, borderColor: needLine }]}>
          <Text style={[styles.needsHeading, { color: sunColor }]}>
            {needsBannerItems.length} need{needsBannerItems.length === 1 ? "s" : ""} you
          </Text>
          {needsBannerItems.map((item) => (
            <Pressable
              key={item.threadId}
              testID={`mobile-needs-item-${item.threadId}`}
              accessibilityRole="button"
              accessibilityLabel={`${item.questionTitle}, ${item.issueTitle}`}
              onPress={() => onOpenIssue(item.threadId, item.key, item.issueTitle)}
              style={({ pressed }) => [styles.needsRow, pressed && styles.pressed]}
            >
              <View style={styles.flex}>
                <Text numberOfLines={2} style={[styles.needsQuestion, { color: colors.text }]}>
                  {item.questionTitle}
                </Text>
                <Text numberOfLines={1} style={[styles.needsIssueTitle, { color: colors.textSecondary }]}>
                  {item.issueTitle}
                </Text>
              </View>
              <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
            </Pressable>
          ))}
        </View>
      )}

      {/* 4-stage pill segmented control (NO Backlog, real live counts) */}
      <View accessibilityRole="tablist" testID="mobile-issues-stage-tabs" style={[styles.segmented, { backgroundColor: colors.surfaceL3 }]}>
        {PR5_BOARD_STAGES.map((st) => {
          const active = stage === st;
          return (
            <Pressable
              key={st}
              testID={`mobile-issues-stage-tab-${st}`}
              accessibilityRole="tab"
              accessibilityState={{ selected: active }}
              onPress={() => setStage(st)}
              style={[styles.segItem, active && [styles.segItemActive, { backgroundColor: colors.background }]]}
            >
              <Text
                numberOfLines={1}
                style={[styles.segLabel, { color: active ? colors.text : colors.textSecondary, fontWeight: active ? "600" : "500" }]}
              >
                {PR5_STAGE_LABELS[st]}{" "}
                <Text
                  testID={`mobile-issues-stage-count-${st}`}
                  style={[styles.segCount, { color: active ? colors.textSecondary : colors.textTertiary }]}
                >
                  {stageCounts[st]}
                </Text>
              </Text>
            </Pressable>
          );
        })}
      </View>

      {isLoading ? (
        <Text style={[styles.emptyCopy, { color: colors.textTertiary }]}>Loading issues…</Text>
      ) : cards.length === 0 ? (
        <Text testID={`mobile-issues-empty-${stage}`} style={[styles.emptyCopy, { color: colors.textTertiary }]}>
          {PR5_EMPTY_STAGE_COPY[stage]}
        </Text>
      ) : (
        cards.map((card) => (
          <MobileIssueCard
            key={card.threadId}
            card={card}
            sunColor={sunColor}
            needBg={needBg}
            needLine={needLine}
            onPress={() => onOpenIssue(card.threadId, card.key, card.title)}
          />
        ))
      )}

      {stage === "done" && (
        <Pressable
          testID="mobile-issues-find-older"
          accessibilityRole="button"
          accessibilityLabel="Find older or cancelled"
          onPress={onOpenOlderIssues}
          style={({ pressed }) => [styles.olderLink, pressed && styles.pressed]}
        >
          <Icon name="search-outline" size={16} color={colors.textTertiary} />
          <Text style={[styles.olderLinkText, { color: colors.textTertiary }]}>Find older or cancelled</Text>
        </Pressable>
      )}
    </ScrollView>
  );
}

function MobileIssueCard({
  card,
  sunColor,
  needBg,
  needLine,
  onPress,
}: {
  card: Pr5BoardCardView;
  sunColor: string;
  needBg: string;
  needLine: string;
  onPress: () => void;
}) {
  const { colors } = useTheme();
  const leadRole = card.lead ? castRoleFor({ id: card.lead.agentId ?? "main", name: card.lead.displayName }) : null;

  return (
    <Pressable
      testID={`mobile-issue-card-${card.threadId}`}
      accessibilityRole="button"
      accessibilityLabel={`${card.title}. ${card.statusText}`}
      onPress={onPress}
      style={({ pressed }) => [
        styles.card,
        {
          backgroundColor: card.isAmberCard ? needBg : colors.surface,
          borderColor: card.isAmberCard ? needLine : colors.border,
        },
        pressed && styles.pressed,
      ]}
    >
      <Text style={[styles.cardTitle, { color: colors.text }]}>{card.title}</Text>

      <View style={styles.statusRow}>
        {!card.isNeedsYou && <WorkItemGlyph state={card.glyph} size={16} />}
        <Text
          numberOfLines={card.wrapStatusLine ? 2 : 1}
          style={[
            styles.statusText,
            {
              color: card.isNeedsYou ? sunColor : card.isFailed ? colors.danger : colors.textSecondary,
              fontWeight: card.isNeedsYou || card.isFailed ? "600" : "400",
            },
          ]}
        >
          {card.statusText}
        </Text>
      </View>

      <View style={styles.footerRow}>
        {card.lead && leadRole ? (
          <View style={styles.crew}>
            <TeammateAvatar role={leadRole} name={card.lead.displayName} size={28} />
            <Text numberOfLines={1} style={[styles.leadName, { color: colors.text }]}>
              {card.lead.displayName}
            </Text>
            {card.visibleHelpers.length > 0 && (
              <View style={styles.helpers}>
                {card.visibleHelpers.map((helper, idx) => (
                  <View key={helper.id} style={idx > 0 ? styles.helperOverlap : undefined}>
                    <TeammateAvatar
                      role={castRoleFor({ id: helper.agentId ?? "main", name: helper.displayName })}
                      name={helper.displayName}
                      size={20}
                    />
                  </View>
                ))}
              </View>
            )}
            {card.extraHelperCount > 0 && (
              <Text style={[styles.extraHelpers, { color: colors.textTertiary }]}>+{card.extraHelperCount}</Text>
            )}
          </View>
        ) : (
          <View style={styles.crew}>
            <WorkItemGlyph state="q" size={20} />
            <Text style={[styles.leadName, { color: colors.textSecondary }]}>No lead yet</Text>
          </View>
        )}

        <Text
          testID={`mobile-issue-card-corner-${card.threadId}`}
          style={[
            styles.cornerLabel,
            { color: card.isRegressionCorner || card.isBuildCorner ? colors.textSecondary : colors.textTertiary },
          ]}
        >
          {card.cornerLabel}
        </Text>
      </View>
    </Pressable>
  );
}

const styles = StyleSheet.create({
  flex: { flex: 1, minWidth: 0 },
  pressed: { opacity: 0.72 },
  needsCard: {
    borderWidth: 1,
    borderRadius: 18,
    paddingTop: 12,
    paddingBottom: 4,
    paddingHorizontal: 15,
    marginBottom: 14,
  },
  needsHeading: {
    fontSize: 13,
    fontWeight: "600",
    marginBottom: 2,
  },
  needsRow: {
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    paddingVertical: 9,
  },
  needsQuestion: {
    fontSize: 15,
    lineHeight: 19,
    fontWeight: "600",
  },
  needsIssueTitle: {
    fontSize: 13,
    lineHeight: 18,
    marginTop: 1,
  },
  segmented: {
    flexDirection: "row",
    borderRadius: 999,
    padding: 3,
    marginBottom: 2,
  },
  segItem: {
    flex: 1,
    height: 36,
    borderRadius: 999,
    alignItems: "center",
    justifyContent: "center",
    paddingHorizontal: 4,
  },
  segItemActive: {
    shadowColor: "#000",
    shadowOffset: { width: 0, height: 1 },
    shadowOpacity: 0.14,
    shadowRadius: 3,
    elevation: 1,
  },
  segLabel: {
    fontSize: 12.5,
  },
  segCount: {
    fontSize: 12,
    opacity: 0.75,
  },
  emptyCopy: {
    fontSize: 14,
    lineHeight: 20,
    paddingVertical: 18,
    paddingHorizontal: 2,
  },
  card: {
    borderWidth: 1,
    borderRadius: 18,
    paddingVertical: 14,
    paddingHorizontal: 15,
    marginTop: 10,
  },
  cardTitle: {
    fontSize: 15,
    lineHeight: 20,
    fontWeight: "600",
    letterSpacing: -0.2,
    marginBottom: 5,
  },
  statusRow: {
    flexDirection: "row",
    alignItems: "flex-start",
    gap: 7,
  },
  statusText: {
    flex: 1,
    fontSize: 14,
    lineHeight: 19,
  },
  footerRow: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    marginTop: 12,
    gap: 8,
  },
  crew: {
    flexDirection: "row",
    alignItems: "center",
    gap: 7,
    minWidth: 0,
    flexShrink: 1,
  },
  leadName: {
    fontSize: 13,
    fontWeight: "600",
    flexShrink: 1,
  },
  helpers: {
    flexDirection: "row",
    alignItems: "center",
  },
  helperOverlap: {
    marginLeft: -5,
  },
  extraHelpers: {
    fontSize: 12,
    fontWeight: "500",
  },
  cornerLabel: {
    fontSize: 12,
    fontWeight: "500",
    flexShrink: 0,
  },
  olderLink: {
    flexDirection: "row",
    alignItems: "center",
    gap: 7,
    height: 44,
    marginTop: 6,
    paddingHorizontal: 4,
  },
  olderLinkText: {
    fontSize: 13,
    fontWeight: "500",
  },
});
