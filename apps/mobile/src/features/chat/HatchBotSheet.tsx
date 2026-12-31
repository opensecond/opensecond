import { HATCH_SUGGESTION_CHIPS, parseBotHatchedBlock, type BotHatchedBlockData } from "@opensecond/client-sync/mentionsAndActions";
import { useState } from "react";
import { ActivityIndicator, KeyboardAvoidingView, Modal, Platform, Pressable, ScrollView, StyleSheet, TextInput, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { api } from "@/services";
import { minTap, useTheme } from "@/theme";
import { Icon, TeammateAvatar, Text, castRoleFor } from "@/ui";

export interface HatchBotSheetProps {
  visible: boolean;
  onClose: () => void;
  /** Optional owning Space id sent when calling `POST /api/agents/hatch`. */
  spaceId?: number;
  /** Optional room id where the inline `bot_hatched` card should be posted. */
  roomId?: number;
  /** Optional custom hatch handler; defaults to `POST /api/agents/hatch`. */
  onHatch?: (prompt: string) => Promise<BotHatchedBlockData>;
  /** Optional callbacks for the inline hatched bot preview actions. */
  onConnect?: (bot: BotHatchedBlockData) => void;
  onOpenChat?: (bot: BotHatchedBlockData) => void;
  onLater?: (bot: BotHatchedBlockData) => void;
  /** Optional initial hatched preview state (useful for pre-populated views/tests). */
  initialHatched?: BotHatchedBlockData | null;
}

interface HatchApiResponse {
  block?: unknown;
  agent?: { id?: string; name?: string; description?: string };
  dmRoomId?: number;
}

async function hatchViaApi(prompt: string, spaceId?: number, roomId?: number): Promise<BotHatchedBlockData> {
  const payload: { prompt: string; spaceId?: number; roomId?: number } = { prompt };
  if (spaceId !== undefined) payload.spaceId = spaceId;
  if (roomId !== undefined) payload.roomId = roomId;

  const response = await api.http.post<HatchApiResponse>("/api/agents/hatch", payload);
  const parsed =
    parseBotHatchedBlock(response?.block) ??
    (response?.block ? parseBotHatchedBlock({ kind: "bot_hatched", payload: response.block }) : null);
  if (parsed) return parsed;
  if (response?.agent?.id && response?.agent?.name) {
    return {
      kind: "bot_hatched",
      agentId: response.agent.id,
      name: response.agent.name,
      purpose: response.agent.description?.trim() || prompt,
      dmRoomId: response.dmRoomId ?? null,
    };
  }
  throw new Error("Could not create bot from that description.");
}

/** Zero-form `+ New bot` chat sheet with starter chips and an inline hatched bot preview. */
export function HatchBotSheet({
  visible,
  onClose,
  spaceId,
  roomId,
  onHatch,
  onConnect,
  onOpenChat,
  onLater,
  initialHatched = null,
}: HatchBotSheetProps) {
  const { colors, radius, spacing, warm } = useTheme();
  const insets = useSafeAreaInsets();
  const [prompt, setPrompt] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [hatched, setHatched] = useState<BotHatchedBlockData | null>(initialHatched);

  const resetAndClose = () => {
    setError(null);
    setSubmitting(false);
    setPrompt("");
    setHatched(initialHatched);
    onClose();
  };

  const handleSubmit = async (overridePrompt?: string) => {
    const trimmed = (overridePrompt ?? prompt).trim();
    if (!trimmed || submitting) return;
    setError(null);
    setSubmitting(true);
    try {
      const result = onHatch ? await onHatch(trimmed) : await hatchViaApi(trimmed, spaceId, roomId);
      setHatched(result);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not hatch bot");
    } finally {
      setSubmitting(false);
    }
  };

  const handleLater = () => {
    if (hatched && onLater) onLater(hatched);
    resetAndClose();
  };

  const borderColor = colors.borderDefault ?? colors.border;
  const sunFill = warm.sun ?? colors.accent;
  const sunInk = warm.sunInk ?? colors.text;

  return (
    <Modal visible={visible} transparent animationType="slide" onRequestClose={resetAndClose} statusBarTranslucent navigationBarTranslucent>
      <KeyboardAvoidingView style={styles.flex} behavior={Platform.OS === "ios" ? "padding" : undefined}>
        <Pressable style={styles.backdrop} onPress={resetAndClose} accessibilityLabel="Close" accessibilityRole="button" />
        <View
          testID="mobile-hatch-bot-sheet"
          style={[
            styles.sheet,
            {
              backgroundColor: colors.surface,
              borderTopLeftRadius: radius.lg,
              borderTopRightRadius: radius.lg,
              paddingTop: spacing.md,
              paddingBottom: insets.bottom + spacing.md,
            },
          ]}
        >
          <View style={[styles.header, { paddingHorizontal: spacing.lg, paddingBottom: spacing.sm, borderBottomColor: borderColor }]}>
            <View style={styles.headerText}>
              <Text variant="headline">What should your new bot do?</Text>
              <Text variant="footnote" tone="secondary">
                Describe it in one sentence — no forms required.
              </Text>
            </View>
            <Pressable
              onPress={resetAndClose}
              accessibilityRole="button"
              accessibilityLabel="Close new bot sheet"
              hitSlop={8}
              style={({ pressed }) => [
                styles.closeBtn,
                { backgroundColor: colors.surfaceRaised, borderRadius: radius.pill, opacity: pressed ? 0.65 : 1 },
              ]}
            >
              <Icon name="close" size={16} color={colors.textSecondary} />
            </Pressable>
          </View>

          <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ padding: spacing.lg, gap: spacing.md }}>
            {hatched ? (
              <View
                testID="mobile-hatch-bot-preview"
                style={[
                  styles.previewCard,
                  {
                    backgroundColor: colors.surfaceRaised,
                    borderColor,
                    borderRadius: radius.md,
                    padding: spacing.md,
                    gap: spacing.md,
                  },
                ]}
              >
                <View style={[styles.previewHeader, { gap: spacing.sm }]}>
                  <View style={[styles.avatarWrap, { backgroundColor: colors.surface, borderRadius: radius.sm }]}>
                    <TeammateAvatar role={castRoleFor({ id: hatched.agentId, name: hatched.name })} name={hatched.name} size={32} />
                  </View>
                  <View style={styles.flex}>
                    <Text variant="callout" weight="600" numberOfLines={1} style={{ color: colors.text }}>
                      {hatched.name}
                    </Text>
                    <Text variant="footnote" tone="secondary">
                      {hatched.purpose}
                    </Text>
                  </View>
                </View>

                {hatched.suggestedConnector ? (
                  <Text variant="caption" tone="tertiary">
                    {`Suggested connector: ${hatched.suggestedConnector}`}
                  </Text>
                ) : null}

                <View style={[styles.previewActions, { gap: spacing.sm }]}>
                  <Pressable
                    testID="mobile-hatch-bot-connect"
                    onPress={() => {
                      onConnect?.(hatched);
                      resetAndClose();
                    }}
                    accessibilityRole="button"
                    accessibilityLabel={`Connect ${hatched.name}`}
                    style={({ pressed }) => [
                      styles.actionPill,
                      { backgroundColor: sunFill, borderColor: "transparent", borderRadius: radius.pill, opacity: pressed ? 0.78 : 1 },
                    ]}
                  >
                    <Text variant="footnote" weight="600" style={{ color: sunInk }}>
                      Connect
                    </Text>
                  </Pressable>
                  <Pressable
                    testID="mobile-hatch-bot-open-chat"
                    onPress={() => {
                      onOpenChat?.(hatched);
                      resetAndClose();
                    }}
                    accessibilityRole="button"
                    accessibilityLabel={`Open chat with ${hatched.name}`}
                    style={({ pressed }) => [
                      styles.actionPill,
                      { backgroundColor: colors.surface, borderColor, borderRadius: radius.pill, opacity: pressed ? 0.72 : 1 },
                    ]}
                  >
                    <Text variant="footnote" weight="600" style={{ color: colors.text }}>
                      Open chat
                    </Text>
                  </Pressable>
                  <Pressable
                    testID="mobile-hatch-bot-later"
                    onPress={handleLater}
                    accessibilityRole="button"
                    accessibilityLabel="Later"
                    style={({ pressed }) => [styles.laterBtn, { opacity: pressed ? 0.65 : 1 }]}
                  >
                    <Text variant="footnote" weight="600" tone="secondary">
                      Later
                    </Text>
                  </Pressable>
                </View>
              </View>
            ) : (
              <>
                <View testID="mobile-hatch-bot-chips" style={[styles.chipsWrap, { gap: spacing.xs }]}>
                  {HATCH_SUGGESTION_CHIPS.slice(0, 3).map((chip, idx) => (
                    <Pressable
                      key={chip}
                      testID={`mobile-hatch-bot-chip-${idx}`}
                      onPress={() => setPrompt(chip)}
                      accessibilityRole="button"
                      accessibilityLabel={chip}
                      style={({ pressed }) => [
                        styles.chip,
                        {
                          backgroundColor: colors.surfaceRaised,
                          borderColor,
                          borderRadius: radius.pill,
                          opacity: pressed ? 0.72 : 1,
                        },
                      ]}
                    >
                      <Text variant="footnote" tone="primary" numberOfLines={1}>
                        {chip}
                      </Text>
                    </Pressable>
                  ))}
                </View>

                <TextInput
                  testID="mobile-hatch-bot-input"
                  value={prompt}
                  onChangeText={setPrompt}
                  multiline
                  editable={!submitting}
                  placeholder="e.g. Watch my inbox and draft replies before 9am"
                  placeholderTextColor={colors.textTertiary}
                  style={[
                    styles.input,
                    {
                      color: colors.text,
                      backgroundColor: colors.surfaceRaised,
                      borderColor,
                      borderRadius: radius.md,
                    },
                  ]}
                  accessibilityLabel="Describe what your new bot should do"
                />

                {error ? (
                  <Text testID="mobile-hatch-bot-error" variant="footnote" tone="danger">
                    {error}
                  </Text>
                ) : null}

                {submitting ? (
                  <View style={[styles.loadingRow, { gap: spacing.sm }]}>
                    <ActivityIndicator size="small" color={colors.accent} />
                    <Text variant="footnote" tone="secondary">
                      Hatching your bot…
                    </Text>
                  </View>
                ) : null}

                <Pressable
                  testID="mobile-hatch-bot-submit"
                  disabled={submitting || prompt.trim() === ""}
                  onPress={() => {
                    handleSubmit().catch(() => undefined);
                  }}
                  accessibilityRole="button"
                  accessibilityLabel="Create bot"
                  accessibilityState={{ disabled: submitting || prompt.trim() === "", busy: submitting }}
                  style={({ pressed }) => [
                    styles.submitBtn,
                    {
                      backgroundColor: pressed ? (warm.sunPressed ?? sunFill) : sunFill,
                      borderRadius: radius.pill,
                      opacity: submitting || prompt.trim() === "" ? 0.5 : 1,
                    },
                  ]}
                >
                  {submitting ? (
                    <ActivityIndicator size="small" color={sunInk} />
                  ) : (
                    <Text variant="headline" align="center" style={{ color: sunInk }}>
                      Create bot
                    </Text>
                  )}
                </Pressable>
              </>
            )}
          </ScrollView>
        </View>
      </KeyboardAvoidingView>
    </Modal>
  );
}

const styles = StyleSheet.create({
  flex: { flex: 1 },
  backdrop: { flex: 1, backgroundColor: "rgba(0,0,0,0.45)" },
  sheet: { maxHeight: "86%" },
  header: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 12,
    borderBottomWidth: StyleSheet.hairlineWidth,
  },
  headerText: { flex: 1, gap: 2 },
  closeBtn: { width: 32, height: 32, alignItems: "center", justifyContent: "center" },
  chipsWrap: { flexDirection: "row", flexWrap: "wrap" },
  chip: {
    borderWidth: StyleSheet.hairlineWidth,
    paddingHorizontal: 12,
    paddingVertical: 8,
    minHeight: 36,
    justifyContent: "center",
  },
  input: {
    borderWidth: StyleSheet.hairlineWidth,
    minHeight: 88,
    paddingHorizontal: 12,
    paddingVertical: 10,
    fontSize: 15,
    lineHeight: 21,
    textAlignVertical: "top",
  },
  loadingRow: { flexDirection: "row", alignItems: "center" },
  previewCard: { borderWidth: StyleSheet.hairlineWidth },
  previewHeader: { flexDirection: "row", alignItems: "center" },
  avatarWrap: { width: 44, height: 44, alignItems: "center", justifyContent: "center", flexShrink: 0 },
  previewActions: { flexDirection: "row", flexWrap: "wrap", alignItems: "center" },
  actionPill: {
    flexGrow: 1,
    minWidth: 96,
    minHeight: minTap,
    borderWidth: StyleSheet.hairlineWidth,
    alignItems: "center",
    justifyContent: "center",
    paddingHorizontal: 14,
  },
  laterBtn: {
    minHeight: minTap,
    alignItems: "center",
    justifyContent: "center",
    paddingHorizontal: 12,
  },
  submitBtn: {
    minHeight: minTap,
    alignSelf: "stretch",
    alignItems: "center",
    justifyContent: "center",
    paddingHorizontal: 24,
    paddingVertical: 8,
  },
});
