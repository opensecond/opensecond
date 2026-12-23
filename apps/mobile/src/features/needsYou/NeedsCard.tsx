import * as Clipboard from "expo-clipboard";
import { useNavigation } from "@react-navigation/native";
import { useQueryClient } from "@tanstack/react-query";
import { useRef, useState, type ReactNode } from "react";
import { Pressable, ScrollView, StyleSheet, View, type ScrollViewInstance } from "react-native";
import type { ApprovalDecision, DecisionChoice, OpenSecondState } from "@/api";
import { afterAnswer } from "@/features/approvals/decision";
import { amountText, decisionFailure, fileLine, kindName, shortHash } from "@/features/approvals/model";
import { ServerImage } from "@/features/files/ServerImage";
import { copyDraftFor } from "@/features/tasks/copyDraft";
import { DeadlineChip } from "@/features/tasks/DeadlineChip";
import { parseInstant, relative } from "@/format/time";
import { inBackground } from "@/log";
import { openTask, resolveThreadRoom } from "@/navigation/openTask";
import { actionsStore, api, prefsStore } from "@/services";
import { queryKeys } from "@/state/query";
import { minTap, monoFont, useTheme } from "@/theme";
import { ActionSheet, Button, Chip, Icon, TeammateAvatar, Text, type SheetAction } from "@/ui";
import { HoldToConfirmButton } from "./HoldToConfirmButton";
import {
  answerLabel,
  askText,
  consequencePreview,
  evidenceDetails,
  gateMeta,
  type ApprovalNeedsItem,
  type NeedsItem,
  type TaskNeedsItem,
} from "./model";
import type { ResolvedDecisionEntry } from "./store";
import { askerOf, cardMeta, holdHint, holdingNote } from "./waiting";
import { PEEK_FACE, PEEK_RISE, PillButton, TextAction } from "./WaitingParts";

/** The front card's corner and the radius of the boxes inside a card (the detail box, a draft, the evidence). */
const DECK_RADIUS = 30;
const INSET_RADIUS = 20;

export interface NeedsCardProps {
  item: NeedsItem;
  agentName: string;
  stateData?: OpenSecondState | null;
  showProject?: boolean;
  tierDeadline?: boolean;
  focusMode?: boolean;
  layout?: "deck" | "list";
  cardWidth?: number;
  onResolved?: (projectKey: string, entry: ResolvedDecisionEntry) => void;
  onSkip?: () => void;
}

function resolveTaskPrimaryAction(item: TaskNeedsItem, selectedChoice: number) {
  const canChooseInline = item.gate === "choose" && item.choiceDecision != null && !item.stale && item.row.reply?.x == null;
  let primaryLabel: string | null = null;
  let primaryChoice: string | null = null;
  if (canChooseInline && item.choiceDecision) {
    const rich = item.choiceDecision.choices ?? [];
    const choiceObj = rich[selectedChoice];
    const opt = choiceObj?.label ?? item.choiceDecision.options?.[selectedChoice] ?? item.choiceDecision.options?.[0];
    if (opt !== undefined) {
      primaryChoice = opt;
      primaryLabel = `Confirm · ${choiceObj?.title ?? answerLabel(opt)}`;
    }
  } else if (item.answers) {
    const first = item.answers.options[0];
    primaryChoice = first ?? "Done";
    primaryLabel = first !== undefined ? answerLabel(first) : "I did it";
  }
  const others = item.answers?.options.slice(1) ?? [];
  return { canChooseInline, primaryLabel, primaryChoice, others };
}

/**
 * Thumb-reach 20-second Decision Card implementing the 4 Typed Decision Gates (Approve, Choose, Take Over, Verify),
 * 3 Risk Tiers (reversible Undo toast, Consequence Preview, and 1.2s press-and-hold confirmation on Tier 3 items),
 * horizontal Choose carousel, and Pinned Thumb Dock in Deck mode.
 */
export function NeedsCard({
  item,
  agentName,
  stateData = null,
  showProject = true,
  tierDeadline = false,
  focusMode = false,
  layout = "list",
  cardWidth,
  onResolved,
  onSkip,
}: NeedsCardProps) {
  const { colors, radius, spacing, warm, scheme } = useTheme();
  const navigation = useNavigation();
  const queryClient = useQueryClient();
  const defaultChoice =
    item.kind === "task" && item.choiceDecision?.recommend != null && item.choiceDecision.recommend >= 0
      ? item.choiceDecision.recommend
      : 0;
  const [selectedChoice, setSelectedChoice] = useState(defaultChoice);
  const [evidenceOpen, setEvidenceOpen] = useState(false);
  const [sheet, setSheet] = useState<"answers" | "later" | null>(null);
  const [copiedDraft, setCopiedDraft] = useState(false);
  const [approvalBusy, setApprovalBusy] = useState(false);
  const [approvalError, setApprovalError] = useState<string | null>(null);
  const bodyScrollRef = useRef<ScrollViewInstance | null>(null);

  const isDeck = layout === "deck";
  const gateInfo = gateMeta(item.gate);
  const isTier3 = item.tier === 3;
  const asked = parseInstant(item.askedAt);
  const evidence = evidenceDetails(item);
  const consequence = consequencePreview(item, selectedChoice, agentName);

  const decision = item.kind === "task" ? (item.choiceDecision ?? item.answers?.decision ?? item.targetIssue?.decision ?? null) : null;
  const parsedAsk = decision ? askText(decision) : null;
  const draft = item.kind === "approval" ? item.approval.text?.trim() || null : parsedAsk?.draft?.trim() || null;

  const openTarget = () => {
    if (item.kind === "approval") {
      navigation.navigate("Approval", { id: item.approval.id });
      return;
    }
    const taskId = item.row.task;
    if (taskId == null) return;
    const threadRoom = resolveThreadRoom(stateData ?? undefined, taskId, item.issue?.threadRoom);
    openTask(navigation, prefsStore.getState().setRoom, taskId, threadRoom);
  };

  const confirmTaskChoice = (choice: string) => {
    if (item.kind !== "task") return;
    const targetId = item.answers?.task ?? item.targetIssue?.id ?? item.row.task;
    if (targetId == null) return;
    const activeDecision = item.choiceDecision ?? item.answers?.decision ?? item.targetIssue?.decision ?? null;
    copyDraftFor(choice, activeDecision);
    actionsStore.getState().decide(targetId, choice);
    onResolved?.(item.projectKey, {
      itemKey: item.itemKey,
      taskId: targetId,
      keyLabel: item.keyLabel,
      headline: item.headline,
      outcome: answerLabel(choice),
      gate: item.gate,
    });
  };

  const deferTaskLater = () => {
    if (item.kind !== "task" || item.row.task == null) return;
    const taskId = item.row.task;
    actionsStore.getState().later(taskId);
    onResolved?.(item.projectKey, {
      itemKey: item.itemKey,
      taskId,
      keyLabel: item.keyLabel,
      headline: item.headline,
      outcome: "Moved to next week",
      gate: item.gate,
    });
  };

  const sendApproval = (decisionKind: ApprovalDecision) => {
    if (item.kind !== "approval" || approvalBusy) return;
    setApprovalBusy(true);
    setApprovalError(null);
    const { approval } = item;
    inBackground(
      (async () => {
        try {
          const updated = await api.approvals.decide(approval.id, decisionKind, approval.payloadHash);
          const after = afterAnswer(approval.id, { ok: updated });
          if (after.set) queryClient.setQueryData(queryKeys.approval(approval.id), after.set);
          for (const queryKey of after.invalidate) {
            inBackground(queryClient.invalidateQueries({ queryKey }), "NeedsCard: invalidateQueries");
          }
          onResolved?.(item.projectKey, {
            itemKey: item.itemKey,
            taskId: approval.task ?? null,
            keyLabel: item.keyLabel,
            headline: item.headline,
            outcome: decisionKind === "approve" ? (isTier3 ? "Authorized via 1.2s hold" : "Approved") : "Rejected",
            gate: item.gate,
          });
        } catch (error) {
          setApprovalError(decisionFailure(error).message);
          for (const queryKey of afterAnswer(approval.id, { error }).invalidate) {
            inBackground(queryClient.invalidateQueries({ queryKey }), "NeedsCard: invalidateAfterError");
          }
        } finally {
          setApprovalBusy(false);
        }
      })(),
      "NeedsCard: approvalDecision",
    );
  };

  const handleCopyDraft = (text: string) => {
    inBackground(
      Clipboard.setStringAsync(text).then(() => setCopiedDraft(true)),
      "NeedsCard: copyDraft",
    );
  };

  const toggleEvidence = () => {
    const next = !evidenceOpen;
    setEvidenceOpen(next);
    if (next && isDeck) {
      requestAnimationFrame(() => bodyScrollRef.current?.scrollToEnd?.({ animated: true }));
    }
  };

  const laterActions: SheetAction[] =
    item.kind === "task" && item.row.task != null
      ? [
          { label: "Not now: next week", icon: "moon-outline", onPress: deferTaskLater },
          {
            label: "Archive: put it away for good",
            icon: "archive-outline",
            onPress: () => {
              const taskId = item.row.task!;
              actionsStore.getState().archive(taskId);
              onResolved?.(item.projectKey, {
                itemKey: item.itemKey,
                taskId,
                keyLabel: item.keyLabel,
                headline: item.headline,
                outcome: "Archived",
                gate: item.gate,
              });
            },
          },
        ]
      : [];

  const asker = askerOf(item, agentName);
  const meta = cardMeta(item, asker.name, showProject);
  const showGateChip = item.gate !== "approve";

  const headerSection = (
    <Pressable
      onPress={openTarget}
      onLongPress={laterActions.length > 0 ? () => setSheet("later") : undefined}
      accessibilityRole="button"
      accessibilityLabel={`${gateInfo.short}: ${item.headline}`}
      accessibilityHint="Opens full details"
      style={({ pressed }) => [{ gap: isDeck ? 7 : spacing.xs + 2, opacity: pressed ? 0.9 : 1 }]}
    >
      <View style={[styles.metaRow, { gap: spacing.sm }]}>
        <Text numberOfLines={1} style={[styles.meta, styles.flex, { color: colors.textTertiary }]}>
          {meta}
        </Text>
        {item.kind === "task" && item.decideBy ? (
          <DeadlineChip day={item.decideBy} hard={item.row.hardBy === true} decide tier={tierDeadline} />
        ) : asked ? (
          <Text style={[styles.meta, styles.tnums, { color: colors.textTertiary }]}>{relative(asked)}</Text>
        ) : null}
      </View>

      {item.blocking || showGateChip ? (
        <View style={[styles.metaChips, { gap: spacing.xs }]}>
          {item.blocking ? <Chip label={`Blocking ${agentName}`} tone="warning" strong /> : null}
          {showGateChip ? <Chip label={focusMode ? gateInfo.full : gateInfo.short} tone={gateInfo.tone} icon={gateInfo.icon} /> : null}
        </View>
      ) : null}

      <Text
        numberOfLines={isDeck ? undefined : focusMode ? 4 : 3}
        style={[isDeck ? styles.deckTitle : styles.listTitle, { color: colors.text }]}
      >
        {item.headline}
      </Text>

      {item.whyNow ? (
        <Text numberOfLines={isDeck ? undefined : focusMode ? 4 : 3} style={[styles.why, { color: colors.textSecondary }]}>
          {item.whyNow}
        </Text>
      ) : null}
    </Pressable>
  );

  const evidenceDrawer =
    evidence.length > 0 && evidenceOpen ? (
      <View
        testID={`evidence-drawer-${item.itemKey}`}
        style={[
          styles.inset,
          {
            borderRadius: INSET_RADIUS,
            borderColor: colors.borderDefault,
            backgroundColor: colors.background,
            padding: spacing.md,
            gap: spacing.sm,
          },
        ]}
      >
        {evidence.map((sec) => (
          <View key={sec.title} style={{ gap: 2 }}>
            <Text variant="caption" weight="600" tone="tertiary" style={styles.upper}>
              {sec.title}
            </Text>
            {sec.lines.map((line, i) => (
              <Text key={`${sec.title}-${i}`} variant="footnote" tone="secondary" selectable style={sec.mono ? styles.mono : undefined}>
                {line}
              </Text>
            ))}
          </View>
        ))}
        <Button label={item.kind === "approval" ? "Open full approval" : "Open full task"} variant="plain" onPress={openTarget} />
      </View>
    ) : null;

  // What a yes sets off and when, as the frames' muted line under the detail box.
  const consequenceBox = consequence ? (
    <View style={[styles.consequence, { gap: spacing.sm, paddingHorizontal: 4 }]}>
      <Icon name="time-outline" size={15} color={colors.textSecondary} />
      <View style={styles.flex}>
        <Text numberOfLines={2} style={[styles.consequenceText, { color: colors.textSecondary }]}>
          {consequence.primary}
        </Text>
        {consequence.note ? (
          <Text variant="caption" tone="tertiary" numberOfLines={2}>
            {consequence.note}
          </Text>
        ) : null}
      </View>
    </View>
  ) : null;

  const gateContent = (
    <GateBody
      item={item}
      agentName={agentName}
      draft={draft}
      truncateDraft={!isDeck}
      cardWidth={cardWidth}
      selectedChoice={selectedChoice}
      onSelectChoice={setSelectedChoice}
      copiedDraft={copiedDraft}
      onCopyDraft={handleCopyDraft}
    />
  );

  const errorBanner = approvalError ? (
    <Text variant="footnote" tone="danger" accessibilityRole="alert">
      {approvalError}
    </Text>
  ) : null;

  const sheetEl =
    sheet && item.kind === "task" ? (
      <ActionSheet
        visible
        title={item.headline}
        actions={
          sheet === "later"
            ? laterActions
            : (item.answers?.options.slice(1) ?? []).map((opt) => ({
                label: answerLabel(opt),
                onPress: () => confirmTaskChoice(opt),
              }))
        }
        onClose={() => setSheet(null)}
      />
    ) : null;

  if (isDeck) {
    return (
      <View testID={`needs-card-${item.itemKey}`} style={styles.deckOuter}>
        {/* The asker's face peeks over the card's top edge; the card covers its lower part. */}
        <View pointerEvents="none" style={[styles.peek, { height: PEEK_RISE }]}>
          <TeammateAvatar role={asker.role} name={asker.name} size={PEEK_FACE} />
        </View>
        <View
          style={[
            styles.deckLift,
            {
              borderRadius: DECK_RADIUS,
              backgroundColor: colors.surfaceL2,
              shadowColor: warm.glassShadow,
              shadowOpacity: scheme === "dark" ? 0.5 : 0.16,
            },
          ]}
        >
          <View style={[styles.card, styles.deckCard, { borderRadius: DECK_RADIUS, borderColor: colors.borderDefault }]}>
            <ScrollView
              ref={bodyScrollRef}
              style={styles.deckBody}
              nestedScrollEnabled
              showsVerticalScrollIndicator={false}
              contentContainerStyle={{ paddingTop: 22, paddingHorizontal: 20, paddingBottom: 2, gap: 14 }}
            >
              {headerSection}
              {gateContent}
              {consequenceBox}
              {errorBanner}
              {evidenceDrawer}
            </ScrollView>

            <View
              testID={`thumb-dock-${item.itemKey}`}
              style={[styles.thumbDock, { paddingHorizontal: 20, paddingTop: 15, paddingBottom: 6 }]}
            >
              {item.kind === "task" ? (
                <DeckTaskThumbDock
                  item={item}
                  selectedChoice={selectedChoice}
                  draft={draft}
                  copiedDraft={copiedDraft}
                  evidenceCount={evidence.length}
                  evidenceOpen={evidenceOpen}
                  onConfirm={confirmTaskChoice}
                  onLater={item.row.task != null ? deferTaskLater : undefined}
                  onCopyDraft={handleCopyDraft}
                  onMore={() => setSheet("answers")}
                  onToggleEvidence={toggleEvidence}
                  onOpen={openTarget}
                  onSkip={onSkip}
                />
              ) : (
                <DeckApprovalThumbDock
                  item={item}
                  busy={approvalBusy}
                  evidenceCount={evidence.length}
                  evidenceOpen={evidenceOpen}
                  onApprove={() => sendApproval("approve")}
                  onReject={() => sendApproval("reject")}
                  onToggleEvidence={toggleEvidence}
                  onOpen={openTarget}
                  onSkip={onSkip}
                />
              )}
            </View>
          </View>
        </View>
        {sheetEl}
      </View>
    );
  }

  return (
    <View
      testID={`needs-card-${item.itemKey}`}
      style={[styles.card, { backgroundColor: colors.surfaceL2, borderRadius: warm.cardRadius, borderColor: colors.borderDefault }]}
    >
      <View style={{ padding: 18, paddingBottom: spacing.md, gap: spacing.md }}>
        {headerSection}
        {gateContent}
        {consequenceBox}
        {errorBanner}

        {item.kind === "task" ? (
          <TaskActionDock
            item={item}
            selectedChoice={selectedChoice}
            focusMode={focusMode}
            onConfirm={confirmTaskChoice}
            onLater={item.row.task != null ? deferTaskLater : undefined}
            onMore={() => setSheet("answers")}
            onOpen={openTarget}
            onSkip={onSkip}
          />
        ) : (
          <ApprovalActionDock
            item={item}
            busy={approvalBusy}
            focusMode={focusMode}
            onApprove={() => sendApproval("approve")}
            onReject={() => sendApproval("reject")}
            onOpen={openTarget}
            onSkip={onSkip}
          />
        )}

        {evidence.length > 0 ? (
          <View style={{ gap: spacing.xs }}>
            <Pressable
              testID={`evidence-toggle-${item.itemKey}`}
              onPress={toggleEvidence}
              accessibilityRole="button"
              accessibilityState={{ expanded: evidenceOpen }}
              accessibilityLabel={`${evidenceOpen ? "Hide" : "Show"} evidence and details (${evidence.length})`}
              style={[
                styles.evidenceToggle,
                {
                  borderRadius: radius.pill,
                  borderColor: colors.borderDefault,
                  paddingHorizontal: spacing.md,
                  paddingVertical: spacing.xs + 2,
                },
              ]}
            >
              <Text variant="footnote" tone="secondary" weight="500">
                {evidenceOpen ? "Hide" : "Show"} evidence & details ({evidence.length})
              </Text>
              <Icon name={evidenceOpen ? "chevron-down" : "chevron-forward"} size={14} color={colors.textSecondary} />
            </Pressable>
            {evidenceDrawer}
          </View>
        ) : null}
      </View>
      {sheetEl}
    </View>
  );
}

function GateBody({
  item,
  agentName,
  draft,
  truncateDraft,
  cardWidth,
  selectedChoice,
  onSelectChoice,
  copiedDraft,
  onCopyDraft,
}: {
  item: NeedsItem;
  agentName: string;
  draft: string | null;
  truncateDraft: boolean;
  cardWidth?: number;
  selectedChoice: number;
  onSelectChoice: (index: number) => void;
  copiedDraft: boolean;
  onCopyDraft: (draft: string) => void;
}) {
  const { colors, radius, spacing } = useTheme();
  const decision = item.kind === "task" ? (item.choiceDecision ?? item.answers?.decision ?? item.targetIssue?.decision ?? null) : null;

  if (item.gate === "choose" && item.kind === "task" && decision) {
    const rich = decision.choices ?? [];
    const options = rich.length > 0 ? rich : (decision.options ?? []).map((label): DecisionChoice => ({ label }));
    const artifacts = item.targetIssue?.artifacts ?? item.issue?.artifacts ?? [];
    if (options.length === 0) return null;
    const choiceCardWidth = Math.max(220, Math.min(284, Math.floor((cardWidth ?? 361) - 68)));

    return (
      <View style={{ gap: spacing.xs }}>
        {options.length > 1 ? (
          <Text variant="caption" tone="tertiary" style={styles.tnums}>
            Swipe options · {Math.min(selectedChoice + 1, options.length)} of {options.length}
          </Text>
        ) : null}
        <ScrollView
          horizontal
          nestedScrollEnabled
          directionalLockEnabled
          showsHorizontalScrollIndicator={false}
          decelerationRate="fast"
          snapToInterval={choiceCardWidth + spacing.sm}
          snapToAlignment="start"
          contentContainerStyle={{ gap: spacing.sm, paddingRight: spacing.md }}
        >
          {options.map((choice, idx) => {
            const picked = selectedChoice === idx;
            const isRec = decision.recommend === idx;
            const title = choice.title ?? answerLabel(choice.label);
            const why = choice.why?.trim() || decision.notes?.[idx]?.trim() || null;
            const fields = (choice.fields ?? []).slice(0, 2);
            const media = (choice.media ?? []).flatMap((id) => artifacts.filter((a) => a.id === id));
            return (
              <Pressable
                key={`${choice.label}-${idx}`}
                testID={`choice-option-${item.itemKey}-${idx}`}
                onPress={() => onSelectChoice(idx)}
                accessibilityRole="radio"
                accessibilityState={{ selected: picked }}
                accessibilityLabel={`${title}${isRec ? ", Recommended" : ""}`}
                style={({ pressed }) => [
                  styles.choiceCard,
                  {
                    width: options.length > 1 ? choiceCardWidth : undefined,
                    borderRadius: 18,
                    borderColor: picked ? colors.selectedBorder : colors.borderDefault,
                    backgroundColor: picked ? colors.selectedBg : colors.background,
                    padding: spacing.md,
                    gap: spacing.xs,
                    opacity: pressed ? 0.85 : 1,
                  },
                ]}
              >
                <View style={[styles.rowBetween, { gap: spacing.xs }]}>
                  <View style={[styles.rowLeft, { gap: spacing.xs }]}>
                    <Icon
                      name={picked ? "radio-button-on" : "radio-button-off"}
                      size={16}
                      color={picked ? colors.accent : colors.textTertiary}
                    />
                    <Text variant="callout" weight="600" style={styles.flex} numberOfLines={2}>
                      {title}
                    </Text>
                  </View>
                  {isRec ? <Chip label="Recommended" tone="needsYou" strong icon="sparkles-outline" /> : null}
                </View>
                {fields.length > 0 ? (
                  <View style={{ gap: 2, paddingLeft: 22 }}>
                    {fields.map((f) => (
                      <Text key={f.k} variant="caption" tone="secondary" numberOfLines={1}>
                        {f.k}: {f.v}
                      </Text>
                    ))}
                  </View>
                ) : null}
                {why ? (
                  <Text variant="footnote" tone="secondary" style={{ paddingLeft: 22 }} numberOfLines={3}>
                    {why}
                  </Text>
                ) : null}
                {media.length > 0 ? (
                  <ScrollView
                    horizontal
                    showsHorizontalScrollIndicator={false}
                    contentContainerStyle={{ gap: spacing.xs, paddingLeft: 22 }}
                  >
                    {media.map((a) => (
                      <ServerImage
                        key={a.id}
                        path={a.thumb ?? a.url}
                        style={{ width: 88, height: 56, borderRadius: radius.sm }}
                        accessibilityLabel={a.caption ?? a.name}
                      />
                    ))}
                  </ScrollView>
                ) : null}
              </Pressable>
            );
          })}
        </ScrollView>
      </View>
    );
  }

  if (item.gate === "approve" && item.tier === 3) {
    // The frames' fact table: what it costs first, then where it goes, what it is, and the payload it is bound to.
    const rows =
      item.kind === "approval"
        ? [
            ...(item.approval.amountCents != null
              ? [{ k: "Amount", v: amountText(item.approval.amountCents, item.currency), mono: false }]
              : []),
            { k: "To", v: item.approval.target, mono: false },
            { k: "Action", v: kindName(item.approval.kind), mono: false },
            { k: "Payload", v: shortHash(item.approval.payloadHash), mono: true },
          ]
        : [
            { k: "Task", v: item.row.title, mono: false },
            { k: "Safeguard", v: "Irreversible or paid · hold 1.2s", mono: false },
          ];
    return (
      <View
        testID={`impact-table-${item.itemKey}`}
        style={[styles.inset, { borderRadius: 16, borderColor: colors.borderDefault, backgroundColor: colors.background }]}
      >
        {rows.map((r, i) => (
          <View
            key={r.k}
            style={[
              styles.impactRow,
              {
                paddingHorizontal: 13,
                paddingVertical: 6,
                borderTopWidth: i === 0 ? 0 : 1,
                borderTopColor: colors.borderDefault,
              },
            ]}
          >
            <Text style={[styles.impactKey, { color: colors.textSecondary }]}>{r.k}</Text>
            <Text numberOfLines={2} style={[styles.impactValue, { color: colors.text }, r.mono ? styles.mono : undefined]}>
              {r.v}
            </Text>
          </View>
        ))}
      </View>
    );
  }

  if (item.gate === "handoff") {
    const staged = decision?.brief ?? [];
    return (
      <View
        style={[
          styles.inset,
          {
            borderRadius: INSET_RADIUS,
            borderColor: colors.borderDefault,
            backgroundColor: colors.background,
            padding: spacing.md,
            gap: spacing.xs,
          },
        ]}
      >
        {staged.map((line, i) => (
          <View key={i} style={[styles.rowLeft, { gap: spacing.xs }]}>
            <Icon name="checkmark-circle" size={14} color={colors.done} />
            <Text variant="footnote" style={styles.flex} numberOfLines={2}>
              {line}
            </Text>
          </View>
        ))}
        <View style={[styles.rowLeft, { gap: spacing.xs }]}>
          <Icon name="lock-closed" size={14} color={colors.warning} />
          <Text variant="footnote" tone="secondary" style={styles.flex} numberOfLines={3}>
            {decision?.context?.trim() || `Only you can complete this step — ${agentName} pauses here until you take over and hand back.`}
          </Text>
        </View>
      </View>
    );
  }

  if (item.gate === "verify") {
    const xPost = item.kind === "task" ? item.row.reply?.x : undefined;
    const files = item.kind === "approval" ? (item.approval.files ?? []) : [];
    return (
      <View style={{ gap: spacing.xs }}>
        <View style={[styles.rowLeft, { gap: spacing.xs, flexWrap: "wrap" }]}>
          {item.kind === "approval" ? (
            <Chip label="SHA-256 bound" tone="done" icon="shield-checkmark-outline" />
          ) : item.stale ? (
            <Chip label="May be outdated" tone="warning" icon="alert-circle-outline" />
          ) : (
            <Chip label="Ready to verify" tone="done" icon="shield-checkmark-outline" />
          )}
          {files.length > 0 ? <Chip label={`${files.length} file${files.length === 1 ? "" : "s"}`} tone="muted" /> : null}
        </View>
        {draft ? (
          <DraftPreviewBox
            label={`Drafted by ${agentName}`}
            text={draft}
            copied={copiedDraft}
            truncate={truncateDraft}
            onCopy={() => onCopyDraft(draft)}
          />
        ) : xPost?.post_text ? (
          <View
            style={[
              styles.inset,
              { borderRadius: INSET_RADIUS, borderColor: colors.borderDefault, backgroundColor: colors.background, padding: spacing.md },
            ]}
          >
            <Text variant="footnote" tone="secondary" numberOfLines={truncateDraft ? 4 : undefined}>
              {xPost.post_text}
            </Text>
          </View>
        ) : files.length > 0 ? (
          <View
            style={[
              styles.inset,
              {
                borderRadius: INSET_RADIUS,
                borderColor: colors.borderDefault,
                backgroundColor: colors.background,
                padding: spacing.md,
                gap: 2,
              },
            ]}
          >
            {files.slice(0, 3).map((f) => (
              <Text key={`${f.sha256}:${f.name}`} variant="caption" tone="secondary" style={styles.mono} numberOfLines={1}>
                {fileLine(f)}
              </Text>
            ))}
          </View>
        ) : null}
      </View>
    );
  }

  if (draft) {
    return (
      <DraftPreviewBox
        label={`Drafted by ${agentName}`}
        text={draft}
        copied={copiedDraft}
        truncate={truncateDraft}
        onCopy={() => onCopyDraft(draft)}
      />
    );
  }

  return null;
}

function DraftPreviewBox({
  label,
  text,
  copied,
  truncate,
  onCopy,
}: {
  label: string;
  text: string;
  copied: boolean;
  truncate: boolean;
  onCopy: () => void;
}) {
  const { colors, spacing } = useTheme();
  return (
    <View
      style={[
        styles.inset,
        {
          borderRadius: INSET_RADIUS,
          borderColor: colors.borderDefault,
          backgroundColor: colors.background,
          padding: spacing.md,
          gap: spacing.xs,
        },
      ]}
    >
      <View style={styles.rowBetween}>
        <Text variant="caption" weight="600" tone="secondary">
          {label}
        </Text>
        <Pressable onPress={onCopy} hitSlop={8} accessibilityRole="button" accessibilityLabel="Copy draft text">
          <Text variant="caption" weight="600">
            {copied ? "Copied" : "Copy"}
          </Text>
        </Pressable>
      </View>
      <Text variant="callout" selectable numberOfLines={truncate ? 6 : undefined}>
        {text}
      </Text>
    </View>
  );
}

/** The quiet row under a deck card's yes: "Not now" at the left, "Full details ›" at the right. */
function DeckTextActions({
  notNow,
  details,
}: {
  notNow: { onPress: () => void; accessibilityLabel: string; disabled?: boolean } | null;
  details: { onPress: () => void; accessibilityLabel: string };
}) {
  return (
    <View style={styles.textActions}>
      {notNow ? (
        <TextAction
          label="Not now"
          muted
          onPress={notNow.onPress}
          disabled={notNow.disabled}
          accessibilityLabel={notNow.accessibilityLabel}
        />
      ) : (
        <View />
      )}
      <TextAction label="Full details" chevron onPress={details.onPress} accessibilityLabel={details.accessibilityLabel} />
    </View>
  );
}

/** What else a deck card can do, smaller and centered under its text actions (skip, copy, reject, the evidence). */
function DeckExtras({ children }: { children: ReactNode }) {
  return <View style={styles.extras}>{children}</View>;
}

function DeckTaskThumbDock({
  item,
  selectedChoice,
  draft,
  copiedDraft,
  evidenceCount,
  evidenceOpen,
  onConfirm,
  onLater,
  onCopyDraft,
  onMore,
  onToggleEvidence,
  onOpen,
  onSkip,
}: {
  item: TaskNeedsItem;
  selectedChoice: number;
  draft: string | null;
  copiedDraft: boolean;
  evidenceCount: number;
  evidenceOpen: boolean;
  onConfirm: (choice: string) => void;
  onLater?: () => void;
  onCopyDraft: (draft: string) => void;
  onMore: () => void;
  onToggleEvidence: () => void;
  onOpen: () => void;
  onSkip?: () => void;
}) {
  const isTier3 = item.tier === 3;
  const { canChooseInline, primaryLabel, primaryChoice, others } = resolveTaskPrimaryAction(item, selectedChoice);
  const otherAnswer = !draft && !canChooseInline && others.length === 1 && others[0]!.trim().toLowerCase() !== "skip" ? others[0]! : null;
  const showMore = !canChooseInline && (others.length > 1 || (Boolean(draft) && others.length > 0));
  // "Not now" puts it off to next week where it can be; otherwise it skips to the next card.
  const notNow = onLater
    ? { onPress: onLater, accessibilityLabel: "Not now, next week" }
    : onSkip
      ? { onPress: onSkip, accessibilityLabel: "Skip" }
      : null;
  const skipExtra = onLater && onSkip ? onSkip : undefined;
  const hasExtras = Boolean(skipExtra || draft || otherAnswer || showMore || evidenceCount > 0);

  return (
    <>
      {primaryLabel && primaryChoice ? (
        isTier3 ? (
          <HoldToConfirmButton
            testID="tier3-hold-btn"
            label={primaryLabel}
            hint={holdHint(item)}
            holdingNote={holdingNote(item)}
            onConfirm={() => onConfirm(primaryChoice)}
          />
        ) : (
          <PillButton label={primaryLabel} height={56} onPress={() => onConfirm(primaryChoice)} />
        )
      ) : (
        <PillButton label={item.row.reply?.x != null ? "Open to reply" : "Open to review"} variant="outline" height={56} onPress={onOpen} />
      )}

      <DeckTextActions
        notNow={notNow}
        details={{ onPress: onOpen, accessibilityLabel: draft ? "Edit draft in full task" : "Open full task" }}
      />

      {hasExtras ? (
        <DeckExtras>
          {skipExtra ? <TextAction label="Skip" small muted onPress={skipExtra} /> : null}
          {draft ? (
            <TextAction
              label={copiedDraft ? "Copied" : "Copy"}
              small
              muted={!copiedDraft}
              onPress={() => onCopyDraft(draft)}
              accessibilityLabel="Copy draft text"
            />
          ) : null}
          {otherAnswer ? <TextAction label={answerLabel(otherAnswer)} small muted onPress={() => onConfirm(otherAnswer)} /> : null}
          {showMore ? <TextAction label="More" small muted onPress={onMore} accessibilityLabel="Other answers" /> : null}
          {evidenceCount > 0 ? (
            <TextAction
              testID={`evidence-toggle-${item.itemKey}`}
              label={evidenceOpen ? "Hide evidence" : "Evidence"}
              small
              muted={!evidenceOpen}
              expanded={evidenceOpen}
              accessibilityLabel={`${evidenceOpen ? "Hide" : "Show"} evidence and details (${evidenceCount})`}
              onPress={onToggleEvidence}
            />
          ) : null}
        </DeckExtras>
      ) : null}
    </>
  );
}

function DeckApprovalThumbDock({
  item,
  busy,
  evidenceCount,
  evidenceOpen,
  onApprove,
  onReject,
  onToggleEvidence,
  onOpen,
  onSkip,
}: {
  item: ApprovalNeedsItem;
  busy: boolean;
  evidenceCount: number;
  evidenceOpen: boolean;
  onApprove: () => void;
  onReject: () => void;
  onToggleEvidence: () => void;
  onOpen: () => void;
  onSkip?: () => void;
}) {
  return (
    <>
      {item.tier === 3 ? (
        <HoldToConfirmButton
          testID="tier3-hold-btn"
          label="Yes, approve"
          hint={holdHint(item)}
          holdingNote={holdingNote(item)}
          loading={busy}
          onConfirm={onApprove}
        />
      ) : (
        <PillButton label="Yes, approve" height={56} onPress={onApprove} loading={busy} />
      )}
      <DeckTextActions
        notNow={onSkip ? { onPress: onSkip, accessibilityLabel: "Skip for now", disabled: busy } : null}
        details={{ onPress: onOpen, accessibilityLabel: "Open full approval" }}
      />
      <DeckExtras>
        <TextAction label="Reject" small muted disabled={busy} onPress={onReject} />
        {evidenceCount > 0 ? (
          <TextAction
            testID={`evidence-toggle-${item.itemKey}`}
            label={evidenceOpen ? "Hide evidence" : "Evidence"}
            small
            muted={!evidenceOpen}
            expanded={evidenceOpen}
            accessibilityLabel={`${evidenceOpen ? "Hide" : "Show"} evidence and details (${evidenceCount})`}
            onPress={onToggleEvidence}
          />
        ) : null}
      </DeckExtras>
    </>
  );
}

function TaskActionDock({
  item,
  selectedChoice,
  focusMode,
  onConfirm,
  onLater,
  onMore,
  onOpen,
  onSkip,
}: {
  item: TaskNeedsItem;
  selectedChoice: number;
  focusMode: boolean;
  onConfirm: (choice: string) => void;
  onLater?: () => void;
  onMore: () => void;
  onOpen: () => void;
  onSkip?: () => void;
}) {
  const { spacing } = useTheme();
  const isTier3 = item.tier === 3;
  const { canChooseInline, primaryLabel, primaryChoice, others } = resolveTaskPrimaryAction(item, selectedChoice);

  return (
    <View style={{ gap: spacing.xs }}>
      {primaryLabel && primaryChoice ? (
        isTier3 ? (
          <HoldToConfirmButton
            testID="tier3-hold-btn"
            label={primaryLabel}
            hint={holdHint(item)}
            holdingNote={holdingNote(item)}
            onConfirm={() => onConfirm(primaryChoice)}
          />
        ) : (
          <Button label={primaryLabel} variant="yes" onPress={() => onConfirm(primaryChoice)} block />
        )
      ) : (
        <Button label={item.row.reply?.x != null ? "Open to reply" : "Open to review"} variant="secondary" onPress={onOpen} block />
      )}

      <View style={[styles.secRow, { gap: spacing.xs }]}>
        {!canChooseInline && others.length === 1 ? (
          <Grow>
            <Button label={answerLabel(others[0]!)} variant="secondary" onPress={() => onConfirm(others[0]!)} block />
          </Grow>
        ) : !canChooseInline && others.length > 1 ? (
          <Grow>
            <Button label="More" variant="secondary" onPress={onMore} accessibilityLabel="Other answers" block />
          </Grow>
        ) : null}
        {onLater ? (
          <Grow>
            <Button label="Later" variant="secondary" onPress={onLater} accessibilityLabel="Not now, next week" block />
          </Grow>
        ) : null}
        {focusMode && onSkip ? (
          <Grow>
            <Button label="Skip" variant="secondary" onPress={onSkip} block />
          </Grow>
        ) : null}
        <Grow>
          <Button label="Open" variant="secondary" onPress={onOpen} block />
        </Grow>
      </View>
    </View>
  );
}

function ApprovalActionDock({
  item,
  busy,
  focusMode,
  onApprove,
  onReject,
  onOpen,
  onSkip,
}: {
  item: ApprovalNeedsItem;
  busy: boolean;
  focusMode: boolean;
  onApprove: () => void;
  onReject: () => void;
  onOpen: () => void;
  onSkip?: () => void;
}) {
  const { spacing } = useTheme();
  return (
    <View style={{ gap: spacing.xs }}>
      {item.tier === 3 ? (
        <HoldToConfirmButton
          testID="tier3-hold-btn"
          label="Yes, approve"
          hint={holdHint(item)}
          holdingNote={holdingNote(item)}
          loading={busy}
          onConfirm={onApprove}
        />
      ) : (
        <Button label="Yes, approve" variant="yes" onPress={onApprove} loading={busy} block />
      )}
      <View style={[styles.secRow, { gap: spacing.xs }]}>
        <Grow>
          <Button label="Reject" variant="secondary" disabled={busy} onPress={onReject} block />
        </Grow>
        {focusMode && onSkip ? (
          <Grow>
            <Button label="Skip" variant="secondary" disabled={busy} onPress={onSkip} block />
          </Grow>
        ) : null}
        <Grow>
          <Button label="Open" variant="secondary" onPress={onOpen} block />
        </Grow>
      </View>
    </View>
  );
}

function Grow({ children }: { children: ReactNode }) {
  return <View style={styles.flex}>{children}</View>;
}

const styles = StyleSheet.create({
  card: { borderWidth: 1, overflow: "hidden" },
  deckOuter: { flexShrink: 1, minHeight: 0 },
  peek: { alignItems: "center", zIndex: 0 },
  deckLift: { flexShrink: 1, minHeight: 0, shadowOffset: { width: 0, height: 14 }, shadowRadius: 22, elevation: 6 },
  deckCard: { flexShrink: 1, minHeight: 0 },
  deckBody: { flexGrow: 0, flexShrink: 1 },
  deckTitle: { fontSize: 27, lineHeight: 31, fontWeight: "600", letterSpacing: -0.97 },
  listTitle: { fontSize: 19, lineHeight: 24, fontWeight: "600", letterSpacing: -0.5 },
  meta: { fontSize: 14 },
  why: { fontSize: 15, lineHeight: 21 },
  metaRow: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  metaChips: { flexDirection: "row", alignItems: "center", flexWrap: "wrap" },
  flex: { flex: 1 },
  tnums: { fontVariant: ["tabular-nums"] },
  consequence: { flexDirection: "row", alignItems: "center" },
  consequenceText: { fontSize: 15 },
  choiceCard: { borderWidth: 1 },
  rowBetween: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  rowLeft: { flexDirection: "row", alignItems: "center", flex: 1 },
  inset: { borderWidth: 1, overflow: "hidden" },
  impactRow: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", minHeight: 40, gap: 12 },
  impactKey: { fontSize: 14 },
  impactValue: { fontSize: 14, fontWeight: "600", textAlign: "right", flexShrink: 1, fontVariant: ["tabular-nums"] },
  mono: { fontFamily: monoFont },
  upper: { textTransform: "uppercase" },
  thumbDock: { gap: 2 },
  textActions: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", marginTop: 4 },
  extras: { flexDirection: "row", flexWrap: "wrap", justifyContent: "center", columnGap: 14, marginTop: -6 },
  secRow: { flexDirection: "row", alignItems: "center" },
  evidenceToggle: {
    minHeight: minTap - 6,
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    borderWidth: StyleSheet.hairlineWidth,
  },
});
