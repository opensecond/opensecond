import * as Clipboard from "expo-clipboard";
import { useState } from "react";
import { ScrollView, View } from "react-native";
import { inBackground } from "@/log";
import { openChat } from "@/navigation/openChat";
import { teammateImportSlug, teammateSlug } from "@/navigation/teammateLink";
import type { RootScreenProps } from "@/navigation/types";
import { useImportTeammate } from "@/state/spaces";
import { useTheme } from "@/theme";
import { Button, CastLineup, Text, TextField } from "@/ui";
import { castRoleFor } from "@/ui/cast";

/**
 * A shared teammate joins your team: opened by an `opensecond://import/teammate/<slug>` link with its slug filled in,
 * or from Home's search with a pasted `opensecond:teammate/<slug>`. Nothing is added until you say Add; once added, its
 * conversation opens.
 */
export function ImportTeammateScreen({ route, navigation }: RootScreenProps<"ImportTeammate">) {
  const { spacing } = useTheme();
  const given = teammateSlug(route.params?.slug);
  const [text, setText] = useState(given ?? "");
  const [problem, setProblem] = useState<string | null>(null);
  const add = useImportTeammate();
  const slug = teammateImportSlug(text) ?? teammateSlug(text);
  const role = slug ? castRoleFor({ id: slug, name: slug }) : undefined;

  const paste = async () => {
    const pasted = await Clipboard.getStringAsync();
    const found = teammateImportSlug(pasted) ?? teammateSlug(pasted);
    if (found) {
      setText(found);
      setProblem(null);
    } else setProblem("That isn't a teammate link. It reads like opensecond:teammate/name.");
  };

  const submit = () => {
    if (!slug) return;
    setProblem(null);
    add.mutate(
      { slug },
      {
        onSuccess: (teammate) => {
          if (teammate.room != null) openChat(navigation, { room: teammate.room });
          else navigation.popTo("Tabs", { screen: "Home" });
        },
        onError: (error) => setProblem(error instanceof Error ? error.message : "Couldn't add the teammate."),
      },
    );
  };

  return (
    <ScrollView contentContainerStyle={{ padding: spacing.xl, gap: spacing.lg }} keyboardShouldPersistTaps="handled">
      <View style={{ gap: spacing.md, alignItems: "center", paddingVertical: spacing.lg }}>
        <CastLineup highlight={role} />
        <Text variant="title" align="center" accessibilityRole="header">
          {slug ? `Add ${slug} to your team?` : "Add a teammate"}
        </Text>
        <Text tone="secondary" align="center">
          A teammate someone shared with you. It joins your team with its own conversation; you can let it go any time.
        </Text>
      </View>
      <TextField
        value={text}
        onChangeText={(typed) => {
          setText(typed);
          setProblem(null);
        }}
        placeholder="opensecond:teammate/name"
        autoCapitalize="none"
        autoCorrect={false}
        accessibilityLabel="Teammate link or name"
      />
      <Button
        label="Paste a teammate link"
        icon="clipboard-outline"
        variant="secondary"
        onPress={() => inBackground(paste(), "Import: paste")}
      />
      {problem ? (
        <Text variant="callout" tone="danger" accessibilityLiveRegion="polite">
          {problem}
        </Text>
      ) : null}
      <Button label="Add to my team" variant="yes" onPress={submit} disabled={!slug} loading={add.isPending} block />
    </ScrollView>
  );
}
