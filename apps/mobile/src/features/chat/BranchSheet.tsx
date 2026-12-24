import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Modal, Pressable, StyleSheet, Switch, TextInput, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import type { ChatMsg } from "@/api";
import { inBackground } from "@/log";
import { api } from "@/services";
import { queryKeys } from "@/state/query";
import { useTheme } from "@/theme";
import { Button, Text } from "@/ui";
import { branchTitleFromText } from "./threadSummary";

export interface BranchSheetProps {
  message: ChatMsg | null;
  onClose: () => void;
  onBranched: (room: number) => void;
}

/** Modal sheet for branching a room message into a tracked task and anchored thread. */
export function BranchSheet({ message, onClose, onBranched }: BranchSheetProps) {
  if (message === null) return null;
  return <BranchSheetModal key={message.id} message={message} onClose={onClose} onBranched={onBranched} />;
}

function BranchSheetModal({ message, onClose, onBranched }: { message: ChatMsg; onClose: () => void; onBranched: (room: number) => void }) {
  const { colors, radius, spacing } = useTheme();
  const insets = useSafeAreaInsets();
  const client = useQueryClient();
  const [title, setTitle] = useState(() => branchTitleFromText(message.text));
  const [brief, setBrief] = useState("");
  const [start, setStart] = useState(true);

  const branch = useMutation({
    mutationFn: async () => {
      const trimmedTitle = title.trim();
      const trimmedBrief = brief.trim();
      return api.chat.branchMessage(message.id, {
        title: trimmedTitle.length > 0 ? trimmedTitle : undefined,
        brief: trimmedBrief.length > 0 ? trimmedBrief : undefined,
        start,
      });
    },
    onSuccess: (reply) => {
      inBackground(client.invalidateQueries({ queryKey: queryKeys.allStates }), "BranchSheet: invalidateQueries");
      onClose();
      onBranched(reply.room);
    },
  });

  const close = () => {
    branch.reset();
    onClose();
  };

  return (
    <Modal visible transparent animationType="slide" onRequestClose={close} statusBarTranslucent navigationBarTranslucent>
      <Pressable style={styles.backdrop} onPress={close} accessibilityLabel="Close" accessibilityRole="button" />
      <View
        style={{
          backgroundColor: colors.surface,
          borderTopLeftRadius: radius.lg,
          borderTopRightRadius: radius.lg,
          padding: spacing.lg,
          paddingBottom: insets.bottom + spacing.md,
          gap: spacing.md,
        }}
      >
        <Text variant="headline">Branch as thread</Text>
        <View style={{ gap: spacing.xs }}>
          <Text variant="caption" tone="secondary">
            Title
          </Text>
          <TextInput
            value={title}
            onChangeText={setTitle}
            placeholder="Thread title"
            placeholderTextColor={colors.textTertiary}
            style={[
              styles.input,
              { color: colors.text, borderColor: colors.border, backgroundColor: colors.background, borderRadius: radius.md },
            ]}
          />
        </View>
        <View style={{ gap: spacing.xs }}>
          <Text variant="caption" tone="secondary">
            Brief (optional)
          </Text>
          <TextInput
            value={brief}
            onChangeText={setBrief}
            multiline
            placeholder="Extra instructions"
            placeholderTextColor={colors.textTertiary}
            style={[
              styles.input,
              styles.multiline,
              { color: colors.text, borderColor: colors.border, backgroundColor: colors.background, borderRadius: radius.md },
            ]}
          />
        </View>
        <View style={styles.switchRow}>
          <Text variant="callout">Start worker immediately</Text>
          <Switch value={start} onValueChange={setStart} />
        </View>
        {branch.isError && (
          <Text variant="footnote" tone="danger">
            {branch.error instanceof Error ? branch.error.message : "Couldn't branch thread"}
          </Text>
        )}
        <View style={[styles.actions, { gap: spacing.sm }]}>
          <Button label="Cancel" variant="plain" onPress={close} />
          <Button label="Branch as thread" onPress={() => branch.mutate()} loading={branch.isPending} disabled={title.trim() === ""} />
        </View>
      </View>
    </Modal>
  );
}

const styles = StyleSheet.create({
  backdrop: { flex: 1, backgroundColor: "rgba(0,0,0,0.35)" },
  input: { borderWidth: StyleSheet.hairlineWidth, paddingHorizontal: 12, paddingVertical: 8, fontSize: 15 },
  multiline: { minHeight: 72, textAlignVertical: "top" },
  switchRow: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  actions: { flexDirection: "row", justifyContent: "flex-end", alignItems: "center" },
});
