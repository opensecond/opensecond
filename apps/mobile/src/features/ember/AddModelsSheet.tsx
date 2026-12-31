import { ADD_MODELS_PATHS, type AddModelsPath, type AddModelsPathId } from "@opensecond/client-sync/modelPicker";
import * as Haptics from "expo-haptics";
import { useState } from "react";
import { Modal, Pressable, ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { inBackground } from "@/log";
import { minTap, useTheme } from "@/theme";
import { Button, Chip, Icon, Text, type IconName } from "@/ui";

export interface AddModelsSheetProps {
  visible: boolean;
  onClose: () => void;
  /** Optional handler invoked when the user chooses one of the 4 guided setup paths. */
  onSelectPath?: (pathId: AddModelsPathId) => void;
}

const PATH_ICONS: Readonly<Record<AddModelsPathId, IconName>> = {
  sign_in: "log-in-outline",
  api_key: "key-outline",
  local_device: "laptop-outline",
  custom_server: "server-outline",
};

const PATH_INSTRUCTIONS: Readonly<Record<AddModelsPathId, { heading: string; steps: readonly string[] }>> = {
  sign_in: {
    heading: "Sign in with an existing account",
    steps: [
      "Open Settings → Providers & models.",
      "Choose Claude, ChatGPT / Codex, or Gemini.",
      "Complete browser sign-in to sync your models across devices.",
    ],
  },
  api_key: {
    heading: "Connect with an API key",
    steps: [
      "Open Settings → Providers & models → Add provider.",
      "Pick Anthropic, OpenAI, Gemini, or OpenRouter.",
      "Paste your API key. It is stored encrypted in your server vault.",
    ],
  },
  local_device: {
    heading: "Run local Ollama models on a device",
    steps: [
      "Install and start Ollama on your Mac or Linux computer.",
      "Make sure the OpenSecond runner is online on that device.",
      "Pull a model (for example `ollama pull qwen2.5-coder`); it appears automatically here.",
    ],
  },
  custom_server: {
    heading: "Point at your own model server",
    steps: [
      "Open Settings → Providers & models → Add provider.",
      "Choose Custom HTTP (Anthropic- or OpenAI-compatible).",
      "Enter your base URL, optional API key, and model IDs.",
    ],
  },
};

/**
 * Guided sheet presenting the 4 paths to add AI models (`Sign in`, `Paste a key`,
 * `Run on a device`, `Your own server`). Forwards selections to `onSelectPath` when
 * provided, or shows concise inline setup instructions otherwise.
 */
export function AddModelsSheet({ visible, onClose, onSelectPath }: AddModelsSheetProps) {
  const { colors, radius, spacing } = useTheme();
  const insets = useSafeAreaInsets();
  const [selectedId, setSelectedId] = useState<AddModelsPathId | null>(null);

  const selectedPath: AddModelsPath | undefined = selectedId ? ADD_MODELS_PATHS.find((p) => p.id === selectedId) : undefined;
  const instructions = selectedId ? PATH_INSTRUCTIONS[selectedId] : undefined;

  const close = () => {
    setSelectedId(null);
    onClose();
  };

  const handlePick = (path: AddModelsPath) => {
    inBackground(Haptics.selectionAsync(), "AddModelsSheet: pick");
    if (onSelectPath) {
      setSelectedId(null);
      onClose();
      onSelectPath(path.id);
      return;
    }
    setSelectedId(path.id);
  };

  return (
    <Modal visible={visible} transparent animationType="slide" onRequestClose={close} statusBarTranslucent navigationBarTranslucent>
      <Pressable style={styles.backdrop} onPress={close} accessibilityLabel="Close" accessibilityRole="button" />
      <View
        testID="add-models-sheet"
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
        <View style={[styles.header, { paddingHorizontal: spacing.lg, paddingBottom: spacing.sm, borderBottomColor: colors.border }]}>
          <View style={styles.headerText}>
            <Text variant="headline" numberOfLines={1}>
              {selectedPath ? selectedPath.title : "Add models"}
            </Text>
            <Text variant="footnote" tone="secondary" numberOfLines={2}>
              {selectedPath ? selectedPath.subtitle : "Choose how you want to connect models to OpenSecond."}
            </Text>
          </View>
          <Pressable
            onPress={close}
            accessibilityRole="button"
            accessibilityLabel="Close add models"
            hitSlop={8}
            style={({ pressed }) => [
              styles.doneBtn,
              { backgroundColor: colors.surfaceRaised, borderRadius: radius.pill, opacity: pressed ? 0.65 : 1 },
            ]}
          >
            <Text variant="footnote" weight="600" tone="secondary">
              Done
            </Text>
          </Pressable>
        </View>

        <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ padding: spacing.lg, gap: spacing.sm }}>
          {selectedPath && instructions ? (
            <View testID={`add-models-instructions-${selectedPath.id}`} style={{ gap: spacing.md }}>
              <View
                style={[
                  styles.instructionsCard,
                  {
                    backgroundColor: colors.surfaceRaised,
                    borderColor: colors.border,
                    borderRadius: radius.md,
                    padding: spacing.md,
                    gap: spacing.sm,
                  },
                ]}
              >
                <Text variant="callout" weight="600">
                  {instructions.heading}
                </Text>
                {instructions.steps.map((step, idx) => (
                  <View key={step} style={[styles.stepRow, { gap: spacing.sm }]}>
                    <View style={[styles.stepBadge, { backgroundColor: colors.background, borderColor: colors.border }]}>
                      <Text variant="caption" weight="600" tone="secondary">
                        {idx + 1}
                      </Text>
                    </View>
                    <Text variant="footnote" tone="secondary" style={styles.flex}>
                      {step}
                    </Text>
                  </View>
                ))}
              </View>
              <Button label="Back to options" variant="secondary" onPress={() => setSelectedId(null)} />
            </View>
          ) : (
            ADD_MODELS_PATHS.map((path) => (
              <Pressable
                key={path.id}
                testID={`add-models-path-${path.id}`}
                onPress={() => handlePick(path)}
                accessibilityRole="button"
                accessibilityLabel={`${path.title}. ${path.subtitle}`}
                style={({ pressed }) => [
                  styles.pathCard,
                  {
                    backgroundColor: colors.surfaceRaised,
                    borderColor: colors.border,
                    borderRadius: radius.md,
                    padding: spacing.md,
                    gap: spacing.sm,
                    opacity: pressed ? 0.72 : 1,
                  },
                ]}
              >
                <View style={[styles.pathHeader, { gap: spacing.sm }]}>
                  <View style={[styles.iconBox, { backgroundColor: colors.surface, borderColor: colors.border, borderRadius: radius.sm }]}>
                    <Icon name={PATH_ICONS[path.id]} size={18} color={colors.accent} />
                  </View>
                  <View style={styles.flex}>
                    <Text variant="callout" weight="600" numberOfLines={1}>
                      {path.title}
                    </Text>
                    <Text variant="footnote" tone="secondary" numberOfLines={2}>
                      {path.subtitle}
                    </Text>
                  </View>
                  <Icon name="chevron-forward" size={16} color={colors.textTertiary} />
                </View>
                <View style={[styles.providersRow, { gap: spacing.xs }]}>
                  {path.providers.map((provider) => (
                    <Chip key={provider} label={provider} tone="muted" />
                  ))}
                </View>
              </Pressable>
            ))
          )}
        </ScrollView>
      </View>
    </Modal>
  );
}

const styles = StyleSheet.create({
  backdrop: { flex: 1, backgroundColor: "rgba(0,0,0,0.45)" },
  sheet: { maxHeight: "82%" },
  header: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 12,
    borderBottomWidth: StyleSheet.hairlineWidth,
  },
  headerText: { flex: 1, gap: 2 },
  doneBtn: { paddingHorizontal: 14, minHeight: 32, alignItems: "center", justifyContent: "center" },
  pathCard: { borderWidth: StyleSheet.hairlineWidth },
  pathHeader: { flexDirection: "row", alignItems: "center" },
  iconBox: { width: 34, height: 34, borderWidth: StyleSheet.hairlineWidth, alignItems: "center", justifyContent: "center" },
  providersRow: { flexDirection: "row", flexWrap: "wrap", paddingLeft: 42 },
  instructionsCard: { borderWidth: StyleSheet.hairlineWidth },
  stepRow: { flexDirection: "row", alignItems: "flex-start" },
  stepBadge: {
    width: 20,
    height: 20,
    borderRadius: 10,
    borderWidth: StyleSheet.hairlineWidth,
    alignItems: "center",
    justifyContent: "center",
    marginTop: 1,
  },
  flex: { flex: 1 },
  minTap: { minHeight: minTap },
});
