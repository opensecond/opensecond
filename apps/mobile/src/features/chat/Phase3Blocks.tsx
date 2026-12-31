import {
  formatMemoryAttributionLine,
  parseActionPromptBlock,
  parseBotHatchedBlock,
  parseMemoryAttributions,
  parseSpawnedThreadBlock,
  type ActionPromptBlockData,
  type BotHatchedBlockData,
  type MemoryAttributionItem,
  type SpawnedThreadBlockData,
} from "@opensecond/client-sync/mentionsAndActions";
import { useState } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import { useTheme } from "@/theme";
import { Icon, TeammateAvatar, Text, castRoleFor } from "@/ui";

export interface ActionPromptBlockViewProps {
  block: ActionPromptBlockData;
  messageId?: number;
  onAction?: (block: ActionPromptBlockData, actionId: string, label: string, messageId?: number) => Promise<void> | void;
}

/** Compact inline 2-button action prompt block with optimistic resolved checkmark state. */
export function ActionPromptBlockView({ block, messageId, onAction }: ActionPromptBlockViewProps) {
  const { colors, radius, spacing, warm } = useTheme();
  const borderColor = colors.borderDefault ?? colors.border;
  const sunFill = warm.sun ?? colors.accent;
  const sunInk = warm.sunInk ?? colors.text;
  const resolvedBg = warm.mintBg ?? colors.surfaceRaised;
  const resolvedLine = warm.mintLine ?? borderColor;
  const resolvedInk = warm.mintInk ?? colors.done;

  const [pendingId, setPendingId] = useState<string | null>(null);
  const [optimisticChoice, setOptimisticChoice] = useState<{ id: string; label: string } | null>(null);
  const [error, setError] = useState<string | null>(null);

  const resolvedId = optimisticChoice?.id ?? block.resolvedActionId ?? null;
  const resolvedLabel = optimisticChoice?.label ?? block.resolvedLabel ?? block.actions.find((a) => a.id === resolvedId)?.label ?? null;
  const isResolved = resolvedId !== null;

  const handlePress = async (actionId: string, label: string) => {
    if (isResolved || pendingId !== null || !onAction) return;
    setError(null);
    setPendingId(actionId);
    setOptimisticChoice({ id: actionId, label });
    try {
      await onAction(block, actionId, label, messageId);
    } catch (err) {
      setOptimisticChoice(null);
      setError(err instanceof Error ? err.message : "Could not complete action");
    } finally {
      setPendingId(null);
    }
  };

  return (
    <View
      testID="mobile-action-prompt-block"
      style={[
        styles.card,
        {
          backgroundColor: colors.surface,
          borderColor,
          borderRadius: radius.md,
          padding: spacing.md,
          gap: spacing.sm,
        },
      ]}
    >
      <Text variant="callout" weight="500" style={{ color: colors.text }}>
        {block.prompt}
      </Text>
      {isResolved ? (
        <View
          testID="mobile-action-prompt-resolved"
          style={[styles.resolvedPill, { backgroundColor: resolvedBg, borderColor: resolvedLine, borderRadius: radius.pill }]}
        >
          <Icon name="checkmark" size={13} color={resolvedInk} weight="bold" />
          <Text variant="caption" weight="600" style={{ color: resolvedInk }}>
            {resolvedLabel ?? "Done"}
          </Text>
        </View>
      ) : (
        <View style={[styles.buttonRow, { gap: spacing.sm }]}>
          {block.actions.map((action, idx) => {
            const isPrimary = action.style === "primary" || (!action.style && idx === 0);
            const isDanger = action.style === "danger";
            const bg = isPrimary ? sunFill : isDanger ? (colors.statusErrorBg ?? colors.surfaceRaised) : colors.surfaceRaised;
            const fg = isPrimary ? sunInk : isDanger ? (colors.statusErrorText ?? colors.danger) : colors.text;
            const btnBorder = isPrimary ? "transparent" : isDanger ? (colors.statusError ?? colors.danger) : borderColor;
            return (
              <Pressable
                key={action.id}
                testID={`mobile-action-prompt-btn-${action.id}`}
                disabled={pendingId !== null || !onAction}
                onPress={() => {
                  handlePress(action.id, action.label).catch(() => undefined);
                }}
                accessibilityRole="button"
                accessibilityLabel={action.label}
                style={({ pressed }) => [
                  styles.actionBtn,
                  {
                    backgroundColor: bg,
                    borderColor: btnBorder,
                    borderRadius: radius.pill,
                    opacity: pressed || pendingId !== null ? 0.72 : 1,
                  },
                ]}
              >
                <Text variant="footnote" weight="600" numberOfLines={1} style={{ color: fg }}>
                  {action.label}
                </Text>
              </Pressable>
            );
          })}
        </View>
      )}
      {error ? (
        <Text testID="mobile-action-prompt-error" variant="caption" tone="danger">
          {error}
        </Text>
      ) : null}
    </View>
  );
}

export interface SpawnedThreadBlockViewProps {
  block: SpawnedThreadBlockData;
  onOpenThread?: (threadId: number) => void;
}

/** Inline card linking to a thread spawned from the conversation ("On it, in its own thread"). */
export function SpawnedThreadBlockView({ block, onOpenThread }: SpawnedThreadBlockViewProps) {
  const { colors, radius, spacing, warm } = useTheme();
  const borderColor = colors.borderDefault ?? colors.border;
  const normalizedStatus = block.status.trim().toLowerCase();
  const statusColor =
    normalizedStatus === "done" || normalizedStatus === "completed"
      ? colors.done
      : normalizedStatus === "blocked" || normalizedStatus === "failed"
        ? (colors.statusWarning ?? colors.needsYou)
        : (warm.work ?? colors.accent);

  const metaParts = [block.agentName, block.status].filter((part): part is string => Boolean(part && part.trim()));

  return (
    <Pressable
      testID="mobile-spawned-thread-block"
      onPress={onOpenThread ? () => onOpenThread(block.threadId) : undefined}
      accessibilityRole={onOpenThread ? "button" : undefined}
      accessibilityLabel={`On it, in its own thread: ${block.title}`}
      style={({ pressed }) => [
        styles.card,
        {
          backgroundColor: colors.surface,
          borderColor,
          borderRadius: radius.md,
          padding: spacing.md,
          opacity: pressed && onOpenThread ? 0.78 : 1,
        },
      ]}
    >
      <View style={[styles.spawnRow, { gap: spacing.sm }]}>
        <View style={[styles.statusDot, { backgroundColor: statusColor }]} />
        <View style={styles.fill}>
          <Text variant="caption" weight="600" tone="secondary" numberOfLines={1}>
            On it, in its own thread
          </Text>
          <Text variant="callout" weight="600" numberOfLines={1} style={{ color: colors.text }}>
            {block.title}
          </Text>
          {block.summary ? (
            <Text variant="caption" tone="secondary" numberOfLines={2}>
              {block.summary}
            </Text>
          ) : null}
          {metaParts.length > 0 ? (
            <Text variant="caption" tone="tertiary" numberOfLines={1}>
              {metaParts.join(" · ")}
            </Text>
          ) : null}
        </View>
        {onOpenThread ? <Icon name="chevron-forward" size={16} color={colors.textTertiary} /> : null}
      </View>
    </Pressable>
  );
}

export interface BotHatchedBlockViewProps {
  block: BotHatchedBlockData;
  onConnect?: (block: BotHatchedBlockData) => void;
  onOpenChat?: (block: BotHatchedBlockData) => void;
  onLater?: (block: BotHatchedBlockData) => void;
}

/** Inline confirmation card for a newly hatched bot with Connect / Open chat / Later actions. */
export function BotHatchedBlockView({ block, onConnect, onOpenChat, onLater }: BotHatchedBlockViewProps) {
  const { colors, radius, spacing, warm } = useTheme();
  const borderColor = colors.borderDefault ?? colors.border;
  const sunFill = warm.sun ?? colors.accent;
  const sunInk = warm.sunInk ?? colors.text;
  const role = castRoleFor({ id: block.agentId, name: block.name });

  return (
    <View
      testID="mobile-bot-hatched-block"
      style={[
        styles.card,
        {
          backgroundColor: colors.surface,
          borderColor,
          borderRadius: radius.md,
          padding: spacing.md,
          gap: spacing.sm,
        },
      ]}
    >
      <View style={[styles.hatchHeader, { gap: spacing.sm }]}>
        <View style={[styles.avatarWrap, { backgroundColor: colors.surfaceRaised, borderRadius: radius.sm }]}>
          <TeammateAvatar role={role} name={block.name} size={28} />
        </View>
        <View style={styles.fill}>
          <Text variant="callout" weight="600" numberOfLines={1} style={{ color: colors.text }}>
            {block.name}
          </Text>
          <Text variant="footnote" tone="secondary" numberOfLines={2}>
            {block.purpose}
          </Text>
        </View>
      </View>
      {block.suggestedConnector ? (
        <Text variant="caption" tone="tertiary" numberOfLines={1}>
          {`Suggested: connect ${block.suggestedConnector}`}
        </Text>
      ) : null}
      <View style={[styles.buttonRow, { gap: spacing.sm }]}>
        {onConnect ? (
          <Pressable
            testID="mobile-bot-hatched-connect"
            onPress={() => onConnect(block)}
            accessibilityRole="button"
            accessibilityLabel={`Connect ${block.name}`}
            style={({ pressed }) => [
              styles.actionBtn,
              { backgroundColor: sunFill, borderColor: "transparent", borderRadius: radius.pill, opacity: pressed ? 0.78 : 1 },
            ]}
          >
            <Text variant="footnote" weight="600" style={{ color: sunInk }}>
              Connect
            </Text>
          </Pressable>
        ) : null}
        {onOpenChat ? (
          <Pressable
            testID="mobile-bot-hatched-open-chat"
            onPress={() => onOpenChat(block)}
            accessibilityRole="button"
            accessibilityLabel={`Open chat with ${block.name}`}
            style={({ pressed }) => [
              styles.actionBtn,
              {
                backgroundColor: colors.surfaceRaised,
                borderColor,
                borderRadius: radius.pill,
                opacity: pressed ? 0.72 : 1,
              },
            ]}
          >
            <Text variant="footnote" weight="600" style={{ color: colors.text }}>
              Open chat
            </Text>
          </Pressable>
        ) : null}
        {onLater ? (
          <Pressable
            testID="mobile-bot-hatched-later"
            onPress={() => onLater(block)}
            accessibilityRole="button"
            accessibilityLabel="Later"
            style={({ pressed }) => [styles.laterBtn, { opacity: pressed ? 0.65 : 1 }]}
          >
            <Text variant="footnote" weight="600" tone="secondary">
              Later
            </Text>
          </Pressable>
        ) : null}
      </View>
    </View>
  );
}

export interface MemoryAttributionLineProps {
  items: readonly MemoryAttributionItem[];
  onPress?: (items: readonly MemoryAttributionItem[]) => void;
}

/** Subtle tappable `"Remembered from <label>"` line rendered beneath assistant bubbles. */
export function MemoryAttributionLine({ items, onPress }: MemoryAttributionLineProps) {
  const { colors, radius, spacing } = useTheme();
  const [expanded, setExpanded] = useState(false);
  const label = formatMemoryAttributionLine(items);
  if (!label) return null;

  const snippets = items.map((item) => item.snippet?.trim()).filter((value): value is string => Boolean(value));

  const handlePress = () => {
    if (onPress) {
      onPress(items);
      return;
    }
    if (snippets.length > 0) {
      setExpanded((prev) => !prev);
    }
  };

  return (
    <View style={styles.attributionWrap}>
      <Pressable
        testID="mobile-memory-attribution-line"
        onPress={handlePress}
        accessibilityRole="button"
        accessibilityLabel={label}
        style={({ pressed }) => [styles.attributionRow, { gap: spacing.xs, opacity: pressed ? 0.65 : 1 }]}
      >
        <Icon name="sparkles-outline" size={12} color={colors.textTertiary} />
        <Text variant="caption" tone="tertiary" numberOfLines={1} style={styles.shrink}>
          {label}
        </Text>
      </Pressable>
      {expanded && snippets.length > 0 ? (
        <View
          testID="mobile-memory-attribution-snippet"
          style={[
            styles.snippetBox,
            {
              backgroundColor: colors.surfaceRaised,
              borderColor: colors.borderDefault ?? colors.border,
              borderRadius: radius.sm,
              paddingHorizontal: spacing.sm,
              paddingVertical: spacing.xs,
            },
          ]}
        >
          {snippets.slice(0, 2).map((snippet, idx) => (
            <Text key={`${idx}-${snippet.slice(0, 12)}`} variant="caption" tone="secondary" numberOfLines={3}>
              {snippet}
            </Text>
          ))}
        </View>
      ) : null}
    </View>
  );
}

export { parseActionPromptBlock, parseBotHatchedBlock, parseMemoryAttributions, parseSpawnedThreadBlock };

const styles = StyleSheet.create({
  card: { borderWidth: StyleSheet.hairlineWidth },
  buttonRow: { flexDirection: "row", flexWrap: "wrap", alignItems: "center" },
  actionBtn: {
    flexGrow: 1,
    minWidth: 96,
    minHeight: 38,
    paddingHorizontal: 14,
    paddingVertical: 8,
    borderWidth: StyleSheet.hairlineWidth,
    alignItems: "center",
    justifyContent: "center",
  },
  laterBtn: {
    minHeight: 38,
    paddingHorizontal: 10,
    alignItems: "center",
    justifyContent: "center",
  },
  resolvedPill: {
    alignSelf: "flex-start",
    flexDirection: "row",
    alignItems: "center",
    gap: 5,
    borderWidth: StyleSheet.hairlineWidth,
    paddingHorizontal: 10,
    paddingVertical: 5,
  },
  spawnRow: { flexDirection: "row", alignItems: "center" },
  statusDot: { width: 8, height: 8, borderRadius: 4, flexShrink: 0 },
  hatchHeader: { flexDirection: "row", alignItems: "center" },
  avatarWrap: { width: 38, height: 38, alignItems: "center", justifyContent: "center", flexShrink: 0 },
  fill: { flex: 1, minWidth: 0, gap: 1 },
  shrink: { flexShrink: 1 },
  attributionWrap: { gap: 4 },
  attributionRow: { flexDirection: "row", alignItems: "center", alignSelf: "flex-start", paddingVertical: 2 },
  snippetBox: { borderWidth: StyleSheet.hairlineWidth, gap: 3 },
});
