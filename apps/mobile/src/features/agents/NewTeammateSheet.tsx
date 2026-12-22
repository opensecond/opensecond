import { useState } from "react";
import { Pressable, ScrollView, StyleSheet, View } from "react-native";
import type { SpaceView } from "@/api";
import { useCreateAgent } from "@/state/queries";
import { useTheme } from "@/theme";
import { Button, PickChip, Sheet, TeammateAvatar, Text, TextField } from "@/ui";
import { PERSONAL_SPACE_ID, newTeammatePrompt, spaceNameOf, teammateSlugFromName, userSpaces, type ChiefOfStaff } from "./spaceTeammates";

export interface NewTeammateSheetContentProps {
  chief: ChiefOfStaff;
  spaces: readonly SpaceView[];
  defaultSpaceId: number;
  mode: "ask" | "manual";
  onModeChange: (mode: "ask" | "manual") => void;
  name: string;
  onNameChange: (value: string) => void;
  spaceId: number;
  onSpaceIdChange: (id: number) => void;
  summary: string;
  onSummaryChange: (value: string) => void;
  busy?: boolean;
  error?: string | null;
  onAskChief: (prompt: string, spaceName: string) => void;
  onCreateManual: () => void;
  onImport: () => void;
}

/**
 * Conversation-first "+ New teammate" body: leads with asking the Chief of Staff,
 * with quiet secondary links for manual setup or importing a shared teammate.
 */
export function NewTeammateSheetContent({
  chief,
  spaces,
  defaultSpaceId,
  mode,
  onModeChange,
  name,
  onNameChange,
  spaceId,
  onSpaceIdChange,
  summary,
  onSummaryChange,
  busy = false,
  error,
  onAskChief,
  onCreateManual,
  onImport,
}: NewTeammateSheetContentProps) {
  const { colors } = useTheme();
  const visibleSpaces = userSpaces(spaces);
  const currentSpaceName = spaceNameOf(mode === "manual" ? spaceId : defaultSpaceId, visibleSpaces);

  if (mode === "ask") {
    return (
      <View style={styles.askWrap}>
        <View style={styles.hero}>
          <TeammateAvatar role="lead" name={chief.name} lead size={60} />
          <Text style={[styles.title, { color: colors.text }]} accessibilityRole="header">
            {`Tell ${chief.name} who you need`}
          </Text>
          <Text style={[styles.subtitle, { color: colors.textSecondary }]}>
            {`Describe what they should help with. ${chief.name} will set up their role, approvals, and limits in ${currentSpaceName}.`}
          </Text>
        </View>

        <View testID="new-teammate-ask-chief">
          <Button
            label={`Ask ${chief.name}`}
            icon="chatbubble-outline"
            block
            onPress={() => onAskChief(newTeammatePrompt(currentSpaceName), currentSpaceName)}
          />
        </View>

        <View style={styles.secondaryLinks}>
          <Pressable
            testID="new-teammate-manual-link"
            onPress={() => onModeChange("manual")}
            accessibilityRole="button"
            style={styles.linkBtn}
          >
            <Text style={[styles.linkText, { color: colors.textSecondary }]}>Or set up manually</Text>
          </Pressable>
          <Text style={{ color: colors.textTertiary }}>·</Text>
          <Pressable testID="new-teammate-import-link" onPress={onImport} accessibilityRole="button" style={styles.linkBtn}>
            <Text style={[styles.linkText, { color: colors.textSecondary }]}>Import</Text>
          </Pressable>
        </View>
      </View>
    );
  }

  return (
    <ScrollView contentContainerStyle={styles.manualWrap} keyboardShouldPersistTaps="handled">
      <TextField value={name} onChangeText={onNameChange} placeholder="Name (e.g. Scout)" accessibilityLabel="Teammate name" autoFocus />

      {visibleSpaces.length > 1 ? (
        <View style={styles.fieldGroup}>
          <Text style={[styles.fieldLabel, { color: colors.textSecondary }]}>Space</Text>
          <View style={styles.chips}>
            {visibleSpaces.map((space) => (
              <PickChip
                key={space.id}
                label={space.name}
                selected={spaceId === space.id}
                check
                accessibilityLabel={`Space ${space.name}`}
                onPress={() => onSpaceIdChange(space.id)}
              />
            ))}
          </View>
        </View>
      ) : null}

      <TextField
        value={summary}
        onChangeText={onSummaryChange}
        placeholder="What should they help with? (optional)"
        accessibilityLabel="Teammate summary"
        multiline
      />

      {error ? (
        <Text variant="footnote" tone="danger">
          {error}
        </Text>
      ) : null}

      <Button label="Create teammate" block disabled={!teammateSlugFromName(name)} loading={busy} onPress={onCreateManual} />
      <Button label={`Back to asking ${chief.name}`} variant="plain" onPress={() => onModeChange("ask")} />
    </ScrollView>
  );
}

/** Bottom sheet for adding a teammate, leading with a conversation with the Chief of Staff. */
export function NewTeammateSheet({
  visible,
  chief,
  spaces,
  defaultSpaceId = PERSONAL_SPACE_ID,
  onClose,
  onAskChief,
  onCreated,
  onImport,
}: {
  visible: boolean;
  chief: ChiefOfStaff;
  spaces: readonly SpaceView[];
  defaultSpaceId?: number;
  onClose: () => void;
  onAskChief: (prompt: string, spaceName: string) => void;
  onCreated?: (agent: { id: string; name: string }) => void;
  onImport: () => void;
}) {
  const createAgent = useCreateAgent();
  const [mode, setMode] = useState<"ask" | "manual">("ask");
  const [name, setName] = useState("");
  const [spaceId, setSpaceId] = useState(defaultSpaceId);
  const [summary, setSummary] = useState("");

  const resetAndClose = () => {
    setMode("ask");
    setName("");
    setSummary("");
    setSpaceId(defaultSpaceId);
    onClose();
  };

  const handleCreate = () => {
    const cleanName = name.trim();
    const id = teammateSlugFromName(cleanName);
    if (!id) return;
    createAgent.mutate(
      {
        id,
        name: cleanName,
        principal: `agent:${id}`,
        homeSpace: spaceId,
        principalKind: "internal_specialist",
        persona: summary.trim() || null,
        enabled: true,
      },
      {
        onSuccess: (page) => {
          resetAndClose();
          onCreated?.({ id: page.agent.id, name: page.agent.name });
        },
      },
    );
  };

  return (
    <Sheet
      visible={visible}
      title={mode === "ask" ? "New teammate" : "Set up manually"}
      onClose={resetAndClose}
      right={{ label: "Close", onPress: resetAndClose }}
    >
      <NewTeammateSheetContent
        chief={chief}
        spaces={spaces}
        defaultSpaceId={defaultSpaceId}
        mode={mode}
        onModeChange={setMode}
        name={name}
        onNameChange={setName}
        spaceId={spaceId}
        onSpaceIdChange={setSpaceId}
        summary={summary}
        onSummaryChange={setSummary}
        busy={createAgent.isPending}
        error={createAgent.error?.message ?? null}
        onAskChief={(prompt, spaceName) => {
          resetAndClose();
          onAskChief(prompt, spaceName);
        }}
        onCreateManual={handleCreate}
        onImport={() => {
          resetAndClose();
          onImport();
        }}
      />
    </Sheet>
  );
}

const styles = StyleSheet.create({
  askWrap: { paddingHorizontal: 20, paddingTop: 10, paddingBottom: 18, gap: 20 },
  hero: { alignItems: "center", gap: 10, paddingHorizontal: 8 },
  title: { fontSize: 22, lineHeight: 28, fontWeight: "700", letterSpacing: -0.45, textAlign: "center" },
  subtitle: { fontSize: 15, lineHeight: 21, textAlign: "center" },
  secondaryLinks: { flexDirection: "row", alignItems: "center", justifyContent: "center", gap: 10 },
  linkBtn: { paddingVertical: 6, paddingHorizontal: 4 },
  linkText: { fontSize: 14, lineHeight: 19, fontWeight: "500" },
  manualWrap: { paddingHorizontal: 20, paddingTop: 6, paddingBottom: 20, gap: 14 },
  fieldGroup: { gap: 8 },
  fieldLabel: { fontSize: 13, lineHeight: 17, fontWeight: "600", paddingHorizontal: 4 },
  chips: { flexDirection: "row", flexWrap: "wrap", gap: 8 },
});
