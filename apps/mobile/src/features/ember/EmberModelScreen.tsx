import { View } from "react-native";
import type { ModelKey } from "@/api";
import { inBackground } from "@/log";
import { usePicker, useProviderPreferences, useSaveProviderPreferences } from "@/state/queries";
import { useTheme } from "@/theme";
import { ErrorState, Icon, ListRow, Loading, Screen, Section, Text, usePullRefresh } from "@/ui";
import { defaultChoices, sameKey } from "./picker";

/** The main room: every room's picker lists the same accounts and models. */
const MAIN_ROOM = 1;

/**
 * Your ember's model: the one every room answers with unless it has one of its own (`defaultChat` in the synced
 * provider preferences). A room picks its own from the model strip under its name.
 */
export function EmberModelScreen() {
  const { colors, spacing } = useTheme();
  const picker = usePicker(MAIN_ROOM);
  const preferences = useProviderPreferences();
  const save = useSaveProviderPreferences();
  const pull = usePullRefresh(() => Promise.all([picker.refetch(), preferences.refetch()]));
  if (picker.isPending || preferences.isPending) return <Loading />;
  if (preferences.isError)
    return <ErrorState message={preferences.error.message} onRetry={() => inBackground(preferences.refetch(), "EmberModel: refetch")} />;
  const prefs = preferences.data;
  const current = prefs.defaultChat ?? null;
  const choices = defaultChoices(picker.data);
  const listed = current !== null && choices.some((c) => sameKey(c.key, current));
  const choose = (key: ModelKey | null) => save.mutate({ ...prefs, defaultChat: key ? { ...key, options: [] } : null });
  const check = <Icon name="checkmark" size={20} color={colors.accent} />;
  return (
    <Screen scroll {...pull}>
      <View style={{ gap: spacing.lg }}>
        <Section
          title="Every channel"
          footer="A channel can have its own: tap the model under its name, at the top of its chat. A change answers from the next message."
        >
          <ListRow
            key="server"
            title="The server's first model"
            subtitle="Whatever the server lists first"
            trailing={current === null ? check : undefined}
            opens={false}
            onPress={save.isPending || current === null ? undefined : () => choose(null)}
          />
          {choices.map((c) => {
            const on = current !== null && sameKey(c.key, current);
            return (
              <ListRow
                key={`${c.key.instanceId}/${c.key.model}`}
                title={c.label}
                trailing={on ? check : undefined}
                opens={false}
                onPress={save.isPending || on ? undefined : () => choose(c.key)}
              />
            );
          })}
          {current !== null && !listed ? (
            <ListRow key="gone" title={current.model} subtitle="Not available now" trailing={check} opens={false} />
          ) : null}
        </Section>
        {save.isError ? (
          <Text variant="footnote" tone="danger">
            {save.error.message}
          </Text>
        ) : null}
      </View>
    </Screen>
  );
}
