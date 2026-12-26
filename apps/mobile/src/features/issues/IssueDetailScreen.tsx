// License: PolyForm-Noncommercial-1.0.0

import {
  PR5_BOARD_STAGES,
  PR5_STAGE_LABELS,
  type Pr5AmberBoxButton,
  type Pr5FinishLinePartView,
} from "@opensecond/client-sync/workItemPresentation";
import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Alert, Pressable, ScrollView, StyleSheet, View } from "react-native";
import { KeyboardStickyView } from "react-native-keyboard-controller";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import Svg, { Line } from "react-native-svg";
import type { AssignmentRole, CheckKind } from "@/api";
import { isIssuesChannel } from "@/features/chat/issuesChannel";
import { Composer } from "@/features/chat/Composer";
import type { RootScreenProps } from "@/navigation/types";
import { api, chatStore } from "@/services";
import { runOptimisticDecisionResponse } from "@/state/optimisticMutations";
import { useOpenSecondState } from "@/state/queries";
import { useTheme } from "@/theme";
import {
  ActionSheet,
  Button,
  FloatingTopBar,
  GlassCircle,
  GlassPill,
  Icon,
  Screen,
  Sheet,
  TeammateAvatar,
  Text,
  TextField,
  castRoleFor,
  floatingBarBottom,
  type SheetAction,
} from "@/ui";
import { useWorkItemDetail, useWorkItemMutations } from "./useWorkItems";
import { WorkItemGlyph } from "./WorkItemGlyph";

type ModalKind =
  | null
  | { kind: "ask_changes" }
  | { kind: "add_work" }
  | { kind: "assign" }
  | { kind: "add_check" }
  | { kind: "waive_check"; targetThreadId: number; checkId: number; label: string }
  | { kind: "add_relation" };

/**
 * Mobile Issues PR 5 finish-line detail screen (`pufMUVMvao`, `kEbCm_xTvd`, `AqMkxxRdrk`).
 * Strictly PR 5 scope: zero PR numbers, CI counts, GitHub or build labels.
 */
export function IssueDetailScreen({ route, navigation }: RootScreenProps<"IssueDetail">) {
  const { threadId, key: initialKey, spaceId, hostRoomId } = route.params;
  const { colors, warm } = useTheme();
  const insets = useSafeAreaInsets();
  const qc = useQueryClient();

  const { thread, view, detail, isLoading, error, taskId, refetch } = useWorkItemDetail(threadId);
  const mutations = useWorkItemMutations(threadId);
  const stateQuery = useOpenSecondState(threadId);

  const [menuOpen, setMenuOpen] = useState(false);
  const [modal, setModal] = useState<ModalKind>(null);
  const [draftText, setDraftText] = useState("");
  const [messageText, setMessageText] = useState("");
  const [sendingMsg, setSendingMsg] = useState(false);

  const [assignAgentId, setAssignAgentId] = useState("");
  const [assignRole, setAssignRole] = useState<AssignmentRole>("contributor");
  const [checkKind, setCheckKind] = useState<CheckKind>("artifact_attached");
  const [checkLabel, setCheckLabel] = useState("");
  const [relationTarget, setRelationTarget] = useState("");
  const [relationKind, setRelationKind] = useState<"depends_on" | "regression_of">("depends_on");

  const okColor = warm.ringMoving ?? warm.okDot;
  const sunTextColor = warm.chipSelectedInk;
  const enabledAgents = (stateQuery.data?.agents ?? []).filter((a) => a.enabled);
  const topInset = floatingBarBottom(insets.top, warm.circle) + 16;

  const handleAmberButton = (btn: Pr5AmberBoxButton) => {
    if (!detail) return;
    if (btn.action === "accept") {
      mutations.accept.mutate(undefined);
      return;
    }
    if (btn.action === "ask_changes") {
      setDraftText("");
      setModal({ kind: "ask_changes" });
      return;
    }
    if (btn.action === "cancel_issue") {
      mutations.transitionStage.mutate({ stage: "canceled", reason: "Canceled by owner" });
      return;
    }
    if (btn.action === "add_work") {
      setDraftText("");
      setModal({ kind: "add_work" });
      return;
    }
    if (btn.action === "pick_choice" && btn.choice) {
      const choice = btn.choice;
      const hasPendingOwnerCheck = detail.proofChecks.some((c) => c.kind === "owner_accepted" && c.status === "pending");
      (async () => {
        if (taskId != null) {
          await runOptimisticDecisionResponse({
            api,
            queryClient: qc,
            chat: chatStore,
            roomId: threadId,
            threadRoom: threadId,
            taskId,
            choice,
            onError: (msg) => Alert.alert("Answer not sent", msg),
          });
        } else {
          await api.threads.sendMessage(threadId, { text: choice });
        }
        if (hasPendingOwnerCheck) {
          await mutations.accept.mutateAsync(choice);
        } else {
          mutations.invalidateAll();
        }
      })().catch((err: unknown) => Alert.alert("Answer not sent", err instanceof Error ? err.message : "Try again."));
    }
  };

  const handleSendMessage = (words: string) => {
    const clean = words.trim();
    if (!clean || sendingMsg) return;
    setSendingMsg(true);
    setMessageText("");
    api.threads
      .sendMessage(threadId, { text: clean })
      .then(() => {
        refetch();
      })
      .catch((err: unknown) => {
        setMessageText(clean);
        Alert.alert("Could not send message", err instanceof Error ? err.message : "Try again.");
      })
      .finally(() => setSendingMsg(false));
  };

  const menuActions: SheetAction[] = [
    {
      label: "Assign lead or helper",
      icon: "person-add-outline",
      onPress: () => {
        setAssignAgentId(enabledAgents[0]?.id ?? "");
        setModal({ kind: "assign" });
      },
    },
    {
      label: "Add proof check",
      icon: "checkmark-circle-outline",
      onPress: () => {
        setCheckLabel("");
        setModal({ kind: "add_check" });
      },
    },
    {
      label: "Link dependency or regression",
      icon: "git-branch-outline",
      onPress: () => {
        setRelationTarget("");
        setModal({ kind: "add_relation" });
      },
    },
    {
      label: "Open thread chat",
      icon: "chatbubble-outline",
      onPress: () => navigation.navigate("Chat", { room: threadId }),
    },
    ...(view?.canCancel
      ? [
          {
            label: "Cancel issue",
            icon: "close-circle-outline" as const,
            destructive: true,
            dividerBefore: true,
            onPress: () => mutations.transitionStage.mutate({ stage: "canceled", reason: "Canceled by owner" }),
          },
        ]
      : []),
  ];

  return (
    <Screen padded={false} underBars>
      <ScrollView
        testID="mobile-issue-detail-scroll"
        style={{ flex: 1, backgroundColor: colors.background }}
        contentContainerStyle={{
          paddingTop: topInset,
          paddingBottom: insets.bottom + 110,
          paddingHorizontal: 18,
        }}
      >
        {isLoading ? (
          <Text style={[styles.mutedBody, { color: colors.textTertiary }]}>Loading issue…</Text>
        ) : error || !view ? (
          <Text style={[styles.mutedBody, { color: colors.textTertiary }]}>{error ?? "No finish-line details are saved yet."}</Text>
        ) : (
          <>
            {/* 4-step stage bar (all green strictly on verified Done) */}
            <View
              testID="mobile-issue-stage-bar"
              accessibilityLabel={view.stageIndex >= 0 ? `Stage ${PR5_STAGE_LABELS[PR5_BOARD_STAGES[view.stageIndex]!]}` : "Cancelled"}
              style={styles.stageBar}
            >
              {PR5_BOARD_STAGES.map((st, idx) => {
                const filled = view.stageIndex >= 0 && idx <= view.stageIndex;
                const current = idx === view.stageIndex;
                const barColor = view.stageBarTone === "verified_done" ? okColor : filled ? colors.text : colors.border;
                return (
                  <View key={st} style={styles.stageStep}>
                    <View style={[styles.stageTrack, { backgroundColor: barColor }]} />
                    <Text
                      style={[
                        styles.stageLabel,
                        { color: current ? colors.text : colors.textTertiary, fontWeight: current ? "600" : "500" },
                      ]}
                    >
                      {PR5_STAGE_LABELS[st]}
                    </Text>
                  </View>
                );
              })}
            </View>

            <Text style={[styles.title, { color: colors.text }]}>{view.title}</Text>

            {view.amberBox ? (
              <View testID="mobile-issue-amber-box" style={[styles.amberBox, { backgroundColor: warm.sunFill, borderColor: warm.sunLine }]}>
                <Text style={[styles.amberTitle, { color: sunTextColor }]}>{view.amberBox.title}</Text>
                {view.amberBox.body ? <Text style={[styles.amberBody, { color: colors.text }]}>{view.amberBox.body}</Text> : null}
                {view.amberBox.attachmentLabel ? (
                  <View style={styles.attachmentRow}>
                    <Text style={[styles.attachmentText, { color: colors.text }]}>{view.amberBox.attachmentLabel}</Text>
                    <Icon name="chevron-forward" size={14} color={colors.text} />
                  </View>
                ) : null}
                <View style={styles.amberButtons}>
                  {view.amberBox.buttons.map((btn) => {
                    const isPrimary = !view.amberBox!.equalWeight && btn.kind === "primary";
                    return (
                      <Pressable
                        key={btn.id}
                        testID={`mobile-issue-amber-btn-${btn.id}`}
                        disabled={mutations.busy}
                        accessibilityRole="button"
                        onPress={() => handleAmberButton(btn)}
                        style={({ pressed }) => [
                          styles.amberBtn,
                          isPrimary
                            ? { backgroundColor: warm.sun }
                            : { backgroundColor: colors.surface, borderWidth: 1, borderColor: colors.border },
                          (pressed || mutations.busy) && styles.pressed,
                        ]}
                      >
                        <Text style={[styles.amberBtnText, { color: isPrimary ? warm.sunInk : colors.text }]}>{btn.label}</Text>
                      </Pressable>
                    );
                  })}
                </View>
              </View>
            ) : view.sentence ? (
              <Text style={[styles.sentence, { color: colors.textSecondary }]}>
                <Text style={[styles.sentenceBold, { color: colors.text }]}>{view.sentence.bold}</Text> {view.sentence.rest}
              </Text>
            ) : null}

            {/* Finish-line parts (connector ONLY when next part depends on current part) */}
            <View testID="mobile-issue-finish-line" style={styles.finishLine}>
              {view.parts.map((part) => (
                <MobilePartRow
                  key={part.threadId}
                  part={part}
                  okColor={okColor}
                  sunColor={sunTextColor}
                  onWaiveCheck={(targetThreadId, checkId, label) => {
                    setDraftText("");
                    setModal({ kind: "waive_check", targetThreadId, checkId, label });
                  }}
                />
              ))}

              {view.parentProofRows.length > 0 && (
                <View testID="mobile-issue-parent-proof-rows" style={styles.parentProofList}>
                  {view.parentProofRows.map((row) => (
                    <View key={row.id} style={styles.proofRow}>
                      <WorkItemGlyph state={row.glyph} size={14} />
                      <Text
                        style={[
                          styles.proofText,
                          {
                            color: row.glyph === "bad" ? colors.danger : colors.textSecondary,
                            fontWeight: row.glyph === "bad" ? "600" : "400",
                          },
                        ]}
                      >
                        {row.label}
                      </Text>
                      {row.waivable && row.checkId != null && (
                        <Pressable
                          testID={`mobile-waive-check-${threadId}-${row.checkId}`}
                          onPress={() => {
                            setDraftText("");
                            setModal({ kind: "waive_check", targetThreadId: threadId, checkId: row.checkId!, label: row.label });
                          }}
                          hitSlop={8}
                        >
                          <Text style={[styles.skipText, { color: colors.textTertiary }]}>Skip</Text>
                        </Pressable>
                      )}
                    </View>
                  ))}
                  {view.parentGithubCaption && (
                    <Text testID="mobile-issue-parent-github-caption" style={[styles.ghCaption, { color: colors.textTertiary }]}>
                      {view.parentGithubCaption}
                    </Text>
                  )}
                </View>
              )}

              {view.showRuleBeforeFinish && <View style={[styles.rule, { backgroundColor: colors.border }]} />}

              {view.ownerAcceptedRow && (
                <View style={styles.partRow}>
                  <View style={styles.partRail}>
                    <WorkItemGlyph state={view.ownerAcceptedRow.glyph} size={22} />
                    <DependencyConnector
                      testID="mobile-issue-owner-connector"
                      kind={view.ownerAcceptedRow.connectsToFinish}
                      solidColor={okColor}
                      dashedColor={colors.borderHeavy}
                    />
                  </View>
                  <View style={styles.partBody}>
                    <Text style={[styles.partTitle, { color: colors.text }]}>{view.ownerAcceptedRow.label}</Text>
                    <Text style={[styles.partSub, { color: colors.textSecondary }]}>{view.ownerAcceptedRow.subtitle}</Text>
                  </View>
                </View>
              )}

              <View testID="mobile-issue-finish-row" style={styles.partRow}>
                <View style={styles.partRail}>
                  <WorkItemGlyph state={view.finishRow.glyph} size={28} />
                </View>
                <View style={styles.partBodyFinal}>
                  <Text style={[styles.finishTitle, { color: colors.text }]}>{view.finishRow.title}</Text>
                  <Text style={[styles.partSub, { color: colors.textSecondary }]}>{view.finishRow.subtitle}</Text>
                  {view.finishRow.showCloseByHand && (
                    <Pressable
                      testID="mobile-issue-close-by-hand"
                      disabled={mutations.busy}
                      accessibilityRole="button"
                      onPress={() =>
                        mutations.transitionStage.mutate({
                          stage: "done",
                          manualClose: true,
                          reason: "Closed by hand",
                        })
                      }
                      style={({ pressed }) => [styles.closeByHandBtn, { borderColor: colors.border }, pressed && styles.pressed]}
                    >
                      <Text style={[styles.closeByHandText, { color: colors.text }]}>Close by hand</Text>
                    </Pressable>
                  )}
                </View>
              </View>
            </View>

            {/* Build and regression chips — zero wrapper view when both are absent */}
            {(view.buildChip || view.regressionChip) && (
              <View testID="mobile-issue-detail-chips" style={styles.chipRow}>
                {view.buildChip && (
                  <View testID="mobile-issue-build-chip" style={[styles.chip, styles.chipInRow, { borderColor: colors.border }]}>
                    <Text
                      style={[
                        styles.chipText,
                        {
                          color: view.buildChip.isShipped ? colors.text : colors.textTertiary,
                          fontWeight: view.buildChip.isShipped ? "600" : "500",
                        },
                      ]}
                    >
                      {view.buildChip.label}
                    </Text>
                  </View>
                )}
                {view.regressionChip && (
                  <Pressable
                    testID="mobile-issue-regression-chip"
                    accessibilityRole="button"
                    onPress={() =>
                      navigation.push("IssueDetail", {
                        threadId: view.regressionChip!.targetThreadId,
                        key: view.regressionChip!.targetKey,
                        spaceId,
                        hostRoomId: thread?.channelId ?? hostRoomId,
                      })
                    }
                    style={({ pressed }) => [styles.chip, styles.chipInRow, { borderColor: colors.border }, pressed && styles.pressed]}
                  >
                    <Text style={[styles.chipText, { color: colors.text }]}>{view.regressionChip.label}</Text>
                    <Icon name="chevron-forward" size={12} color={colors.text} />
                  </Pressable>
                )}
              </View>
            )}

            {view.lastMoveLine && (
              <Text testID="mobile-issue-last-move" style={[styles.lastMove, { color: colors.textTertiary }]}>
                {view.lastMoveLine}
              </Text>
            )}
          </>
        )}
      </ScrollView>

      <FloatingTopBar
        testID="issue-detail-top-bar"
        left={<GlassCircle testID="issue-detail-back" icon="chevron-back" label="Back" onPress={() => navigation.goBack()} />}
        center={
          <GlassPill style={{ height: warm.capsule, paddingHorizontal: 18, justifyContent: "center" }}>
            <Text style={[styles.headerKey, { color: colors.text }]}>{view?.key ?? initialKey ?? `Thread ${threadId}`}</Text>
          </GlassPill>
        }
        right={
          <GlassCircle testID="issue-detail-menu" icon="ellipsis-horizontal" label="Issue actions" onPress={() => setMenuOpen(true)} />
        }
      />

      {view && (
        <KeyboardStickyView style={[styles.dock, { bottom: Math.max(insets.bottom, 12) }]}>
          <Composer
            text={messageText}
            setText={setMessageText}
            placeholder={view.composerPlaceholder}
            working={sendingMsg}
            onStop={() => undefined}
            onSend={(words) => handleSendMessage(words)}
          />
        </KeyboardStickyView>
      )}

      <ActionSheet visible={menuOpen} title={view?.key ?? "Issue"} actions={menuActions} onClose={() => setMenuOpen(false)} />

      {/* Ask for changes sheet */}
      <Sheet
        visible={modal?.kind === "ask_changes"}
        title="Ask for changes"
        onClose={() => setModal(null)}
        footer={
          <Button
            label="Send back to Working"
            disabled={!draftText.trim() || mutations.busy}
            onPress={() => {
              const reason = draftText.trim();
              if (!reason) return;
              mutations.transitionStage.mutate({ stage: "working", reason }, { onSuccess: () => setModal(null) });
            }}
          />
        }
      >
        <View style={styles.sheetPad}>
          <TextField
            value={draftText}
            onChangeText={setDraftText}
            placeholder="What should change?"
            accessibilityLabel="What should change?"
          />
        </View>
      </Sheet>

      {/* Add work sheet */}
      <Sheet
        visible={modal?.kind === "add_work"}
        title="What should be added?"
        onClose={() => setModal(null)}
        footer={
          <Button
            label="Add part"
            disabled={!draftText.trim() || mutations.busy}
            onPress={() => {
              const title = draftText.trim();
              if (!title || !detail) return;
              const targetChannelId =
                thread?.channelId ??
                hostRoomId ??
                stateQuery.data?.rooms?.find((r) => isIssuesChannel(r) && (spaceId == null || r.space == null || r.space === spaceId))?.id;
              if (targetChannelId == null) {
                Alert.alert("Could not add work", "Still loading this issue's channel. Try again in a moment.");
                return;
              }
              mutations.addWork.mutate(
                { channelId: targetChannelId, title, currentStage: detail.stage },
                { onSuccess: () => setModal(null) },
              );
            }}
          />
        }
      >
        <View style={styles.sheetPad}>
          <TextField value={draftText} onChangeText={setDraftText} placeholder="New part title" accessibilityLabel="New part title" />
        </View>
      </Sheet>

      {/* Assign lead or helper sheet */}
      <Sheet
        visible={modal?.kind === "assign"}
        title="Assign lead or helper"
        onClose={() => setModal(null)}
        footer={
          <Button
            label="Save"
            disabled={!assignAgentId || mutations.busy}
            onPress={() =>
              mutations.upsertAssignment.mutate(
                { principalKind: "agent", agentId: assignAgentId, role: assignRole },
                { onSuccess: () => setModal(null) },
              )
            }
          />
        }
      >
        <View style={styles.sheetPad}>
          <Text style={[styles.sheetLabel, { color: colors.textSecondary }]}>Agent</Text>
          <View style={styles.pillRow}>
            {enabledAgents.map((a) => {
              const active = assignAgentId === a.id;
              return (
                <Pressable
                  key={a.id}
                  onPress={() => setAssignAgentId(a.id)}
                  style={[
                    styles.selectPill,
                    { borderColor: active ? colors.text : colors.border, backgroundColor: active ? colors.surfaceRaised : colors.surface },
                  ]}
                >
                  <Text style={{ fontSize: 13, fontWeight: active ? "600" : "400", color: colors.text }}>{a.name}</Text>
                </Pressable>
              );
            })}
          </View>
          <Text style={[styles.sheetLabel, { color: colors.textSecondary, marginTop: 14 }]}>Role</Text>
          <View style={styles.pillRow}>
            {(["lead", "contributor", "reviewer", "approver"] as const).map((r) => {
              const active = assignRole === r;
              return (
                <Pressable
                  key={r}
                  onPress={() => setAssignRole(r)}
                  style={[
                    styles.selectPill,
                    { borderColor: active ? colors.text : colors.border, backgroundColor: active ? colors.surfaceRaised : colors.surface },
                  ]}
                >
                  <Text style={{ fontSize: 13, fontWeight: active ? "600" : "400", color: colors.text }}>{r}</Text>
                </Pressable>
              );
            })}
          </View>
          {view && view.helpers.length > 0 && (
            <View style={{ marginTop: 14, gap: 8 }}>
              <Text style={[styles.sheetLabel, { color: colors.textSecondary }]}>Current helpers</Text>
              {view.helpers.map((h) => (
                <Pressable
                  key={h.id}
                  onPress={() => mutations.removeAssignment.mutate(h.id)}
                  style={[styles.helperRemoveRow, { borderColor: colors.border }]}
                >
                  <Text style={{ color: colors.text, fontSize: 14 }}>
                    {h.displayName} ({h.role})
                  </Text>
                  <Text style={{ color: colors.textTertiary, fontSize: 13 }}>Remove</Text>
                </Pressable>
              ))}
            </View>
          )}
        </View>
      </Sheet>

      {/* Add proof check sheet */}
      <Sheet
        visible={modal?.kind === "add_check"}
        title="Add proof check"
        onClose={() => setModal(null)}
        footer={
          <Button
            label="Add"
            disabled={!checkLabel.trim() || mutations.busy}
            onPress={() =>
              mutations.addCheck.mutate({ kind: checkKind, label: checkLabel.trim(), required: true }, { onSuccess: () => setModal(null) })
            }
          />
        }
      >
        <View style={styles.sheetPad}>
          <View style={styles.pillRow}>
            {(
              [
                ["artifact_attached", "Report or file"],
                ["owner_accepted", "Your acceptance"],
                ["custom", "Custom"],
              ] as const
            ).map(([k, lbl]) => {
              const active = checkKind === k;
              return (
                <Pressable
                  key={k}
                  onPress={() => setCheckKind(k)}
                  style={[
                    styles.selectPill,
                    { borderColor: active ? colors.text : colors.border, backgroundColor: active ? colors.surfaceRaised : colors.surface },
                  ]}
                >
                  <Text style={{ fontSize: 13, fontWeight: active ? "600" : "400", color: colors.text }}>{lbl}</Text>
                </Pressable>
              );
            })}
          </View>
          <View style={{ marginTop: 12 }}>
            <TextField value={checkLabel} onChangeText={setCheckLabel} placeholder="e.g. Test report" accessibilityLabel="Check label" />
          </View>
        </View>
      </Sheet>

      {/* Waive check sheet */}
      <Sheet
        visible={modal?.kind === "waive_check"}
        title={modal?.kind === "waive_check" ? `Skip “${modal.label}”` : "Skip check"}
        onClose={() => setModal(null)}
        footer={
          <Button
            label="Skip check"
            disabled={!draftText.trim() || mutations.busy}
            onPress={() => {
              if (modal?.kind !== "waive_check") return;
              const reason = draftText.trim();
              if (!reason) return;
              mutations.updateCheck.mutate(
                { targetThreadId: modal.targetThreadId, checkId: modal.checkId, request: { status: "waived", waiveReason: reason } },
                { onSuccess: () => setModal(null) },
              );
            }}
          />
        }
      >
        <View style={styles.sheetPad}>
          <TextField
            value={draftText}
            onChangeText={setDraftText}
            placeholder="Reason required"
            accessibilityLabel="Reason for skipping check"
          />
        </View>
      </Sheet>

      {/* Add relation sheet */}
      <Sheet
        visible={modal?.kind === "add_relation"}
        title="Link issue"
        onClose={() => setModal(null)}
        footer={
          <Button
            label="Save link"
            disabled={!relationTarget.trim() || mutations.busy}
            onPress={() => {
              const targetNum = Number(relationTarget.replace(/\D/g, ""));
              if (!Number.isSafeInteger(targetNum) || targetNum <= 0) return;
              mutations.addRelation.mutate({ toThreadId: targetNum, kind: relationKind }, { onSuccess: () => setModal(null) });
            }}
          />
        }
      >
        <View style={styles.sheetPad}>
          <View style={styles.pillRow}>
            {(
              [
                ["depends_on", "Starts after"],
                ["regression_of", "Regression of"],
              ] as const
            ).map(([k, lbl]) => {
              const active = relationKind === k;
              return (
                <Pressable
                  key={k}
                  onPress={() => setRelationKind(k)}
                  style={[
                    styles.selectPill,
                    { borderColor: active ? colors.text : colors.border, backgroundColor: active ? colors.surfaceRaised : colors.surface },
                  ]}
                >
                  <Text style={{ fontSize: 13, fontWeight: active ? "600" : "400", color: colors.text }}>{lbl}</Text>
                </Pressable>
              );
            })}
          </View>
          <View style={{ marginTop: 12 }}>
            <TextField
              value={relationTarget}
              onChangeText={setRelationTarget}
              placeholder="Target thread ID (e.g. 431)"
              accessibilityLabel="Target thread ID"
              keyboardType="number-pad"
            />
          </View>
        </View>
      </Sheet>
    </Screen>
  );
}

function DependencyConnector({
  kind,
  solidColor,
  dashedColor,
  testID,
}: {
  kind: "solid_ok" | "dashed";
  solidColor: string;
  dashedColor: string;
  testID?: string;
}) {
  const [height, setHeight] = useState(0);
  if (kind === "solid_ok") {
    return <View testID={testID} style={[styles.connector, { backgroundColor: solidColor }]} />;
  }
  const svgHeight = height > 0 ? height : "100%";
  return (
    <View
      testID={testID}
      style={styles.connector}
      onLayout={(e) => {
        const next = Math.round(e.nativeEvent.layout.height);
        if (next > 0 && next !== height) setHeight(next);
      }}
    >
      <Svg width={2} height={svgHeight} style={styles.connectorSvg}>
        <Line x1={1} y1={0} x2={1} y2={svgHeight} stroke={dashedColor} strokeWidth={2} strokeDasharray="4 4" />
      </Svg>
    </View>
  );
}

function MobilePartRow({
  part,
  okColor,
  sunColor,
  onWaiveCheck,
}: {
  part: Pr5FinishLinePartView;
  okColor: string;
  sunColor: string;
  onWaiveCheck: (targetThreadId: number, checkId: number, label: string) => void;
}) {
  const { colors } = useTheme();
  const dashed = part.faceTone === "todo" || part.faceTone === "x";
  const ringColor =
    part.faceTone === "done" || part.faceTone === "go"
      ? okColor
      : part.faceTone === "bad"
        ? colors.danger
        : part.faceTone === "hand"
          ? colors.textTertiary
          : part.faceTone === "need"
            ? sunColor
            : colors.borderHeavy;

  return (
    <View testID={`mobile-issue-part-${part.threadId}`} style={styles.partRow}>
      <View style={styles.partRail}>
        <View style={[styles.partNode, { borderColor: ringColor, borderStyle: dashed ? "dashed" : "solid" }]}>
          <View style={{ opacity: dashed ? 0.5 : 1 }}>
            {part.lead ? (
              <TeammateAvatar
                role={castRoleFor({ id: part.lead.agentId ?? "main", name: part.lead.displayName })}
                name={part.lead.displayName}
                size={31}
              />
            ) : (
              <WorkItemGlyph state="q" size={20} />
            )}
          </View>
          {part.cornerGlyph && (
            <View
              testID={`mobile-issue-corner-badge-${part.threadId}`}
              style={[styles.cornerBadge, { backgroundColor: colors.background, borderColor: colors.background }]}
            >
              <WorkItemGlyph state={part.cornerGlyph} size={13} hollowColor={colors.textTertiary} />
            </View>
          )}
        </View>
        {part.connectsToNext && (
          <DependencyConnector
            testID={`mobile-issue-connector-${part.threadId}`}
            kind={part.connectsToNext}
            solidColor={okColor}
            dashedColor={colors.borderHeavy}
          />
        )}
      </View>
      <View style={styles.partBody}>
        <Text
          style={[
            styles.partTitle,
            {
              color: part.isCanceled || part.isMuted ? colors.textSecondary : colors.text,
              textDecorationLine: part.isCanceled ? "line-through" : "none",
            },
          ]}
        >
          {part.title}
        </Text>
        <Text style={[styles.partSub, { color: colors.textSecondary }]}>{part.subtitle}</Text>
        {part.proofRows.map((row) => (
          <View key={row.id} style={styles.proofRow}>
            <WorkItemGlyph state={row.glyph} size={14} />
            <Text
              style={[
                styles.proofText,
                {
                  color: row.glyph === "bad" ? colors.danger : colors.textSecondary,
                  fontWeight: row.glyph === "bad" ? "600" : "400",
                },
              ]}
            >
              {row.label}
            </Text>
            {row.waivable && row.checkId != null && (
              <Pressable
                testID={`mobile-waive-check-${part.threadId}-${row.checkId}`}
                onPress={() => onWaiveCheck(part.threadId, row.checkId!, row.label)}
                hitSlop={8}
              >
                <Text style={[styles.skipText, { color: colors.textTertiary }]}>Skip</Text>
              </Pressable>
            )}
          </View>
        ))}
        {part.githubCaption && (
          <Text testID={`mobile-issue-part-github-caption-${part.threadId}`} style={[styles.ghCaption, { color: colors.textTertiary }]}>
            {part.githubCaption}
          </Text>
        )}
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  pressed: { opacity: 0.7 },
  mutedBody: { fontSize: 14, lineHeight: 20, paddingVertical: 16 },
  headerKey: { fontSize: 16, fontWeight: "600", letterSpacing: -0.2 },
  stageBar: { flexDirection: "row", gap: 5, marginBottom: 18 },
  stageStep: { flex: 1 },
  stageTrack: { height: 4, borderRadius: 999, marginBottom: 6 },
  stageLabel: { fontSize: 12 },
  title: { fontSize: 24, lineHeight: 29, fontWeight: "600", letterSpacing: -0.75 },
  sentence: { fontSize: 16, lineHeight: 23, marginTop: 10 },
  sentenceBold: { fontWeight: "600" },
  amberBox: { borderWidth: 1, borderRadius: 18, padding: 15, marginTop: 16 },
  amberTitle: { fontSize: 16, fontWeight: "600" },
  amberBody: { fontSize: 15, lineHeight: 21, marginTop: 4, marginBottom: 13 },
  attachmentRow: { flexDirection: "row", alignItems: "center", gap: 5, marginBottom: 14 },
  attachmentText: { fontSize: 15, fontWeight: "600" },
  amberButtons: { flexDirection: "row", gap: 8 },
  amberBtn: { flex: 1, height: 46, borderRadius: 999, alignItems: "center", justifyContent: "center", paddingHorizontal: 12 },
  amberBtnText: { fontSize: 15, fontWeight: "600" },
  finishLine: { marginTop: 22 },
  partRow: { flexDirection: "row", gap: 14 },
  partRail: { width: 38, alignItems: "center" },
  partNode: { width: 38, height: 38, borderRadius: 19, borderWidth: 2, alignItems: "center", justifyContent: "center" },
  cornerBadge: { position: "absolute", right: -5, bottom: -5, borderWidth: 2, borderRadius: 999 },
  connector: { flex: 1, minHeight: 14, width: 2, marginVertical: 3 },
  connectorSvg: { position: "absolute", top: 0, right: 0, bottom: 0, left: 0 },
  partBody: { flex: 1, minWidth: 0, paddingBottom: 18 },
  partBodyFinal: { flex: 1, minWidth: 0 },
  partTitle: { fontSize: 15, lineHeight: 20, fontWeight: "500" },
  partSub: { fontSize: 13, lineHeight: 18, marginTop: 1 },
  proofRow: { flexDirection: "row", alignItems: "center", gap: 7, marginTop: 5 },
  parentProofList: { marginBottom: 14 },
  proofText: { flex: 1, fontSize: 13, lineHeight: 18 },
  ghCaption: { fontSize: 11, lineHeight: 15, marginTop: 4 },
  skipText: { fontSize: 12, fontWeight: "500" },
  rule: { height: 1, marginTop: 2, marginBottom: 18 },
  finishTitle: { fontSize: 15, lineHeight: 20, fontWeight: "600" },
  closeByHandBtn: {
    alignSelf: "flex-start",
    height: 36,
    borderRadius: 999,
    borderWidth: 1,
    paddingHorizontal: 14,
    justifyContent: "center",
    marginTop: 9,
  },
  closeByHandText: { fontSize: 13, fontWeight: "600" },
  chipRow: { flexDirection: "row", flexWrap: "wrap", gap: 8, marginTop: 10 },
  chipInRow: { marginTop: 0 },
  chip: {
    alignSelf: "flex-start",
    flexDirection: "row",
    alignItems: "center",
    gap: 5,
    height: 26,
    paddingHorizontal: 10,
    borderRadius: 999,
    borderWidth: 1,
    marginTop: 10,
  },
  chipText: { fontSize: 12, fontWeight: "600" },
  lastMove: { fontSize: 12, lineHeight: 17, marginTop: 12 },
  dock: { position: "absolute", left: 0, right: 0 },
  sheetPad: { padding: 16 },
  sheetLabel: { fontSize: 13, fontWeight: "600", marginBottom: 8 },
  pillRow: { flexDirection: "row", flexWrap: "wrap", gap: 8 },
  selectPill: { height: 34, borderRadius: 999, borderWidth: 1, paddingHorizontal: 12, justifyContent: "center" },
  helperRemoveRow: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    borderWidth: 1,
    borderRadius: 12,
    paddingHorizontal: 12,
    paddingVertical: 10,
  },
});
