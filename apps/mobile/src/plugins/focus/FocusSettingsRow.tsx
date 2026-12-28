import { useNavigation } from "@react-navigation/native";
import { View } from "react-native";
import { focusOn, focusStatusLine, toggleUpdate, turnOnFocus } from "@opensecond/ext-focus/model";
import { useFocusConfig, useSetFocusConfig } from "@/state/queries";
import { useTheme } from "@/theme";
import { Button, ListRow, Section } from "@/ui";
import type { MobilePluginSlotComponentProps } from "../tokens";

/** Settings › Connections row for Focus: status summary, navigation to Focus screen, and one-tap turn-on while off. */
export function FocusSettingsRow({ context }: MobilePluginSlotComponentProps) {
  if (context?.group !== "connections") return null;
  return <FocusSettingsRowContent />;
}

function FocusSettingsRowContent() {
  const { spacing } = useTheme();
  const navigation = useNavigation();
  const config = useFocusConfig();
  const turnOn = useSetFocusConfig();
  const off = config.data !== undefined && !focusOn(config.data);
  return (
    <View style={{ gap: spacing.sm }}>
      <Section title="Focus">
        <ListRow
          key="focus"
          icon="layers-outline"
          title="Focus"
          subtitle={config.data ? focusStatusLine(config.data.status).text : "Keeps track of what you're working on in each channel"}
          onPress={() => navigation.navigate("Focus")}
        />
      </Section>
      {off ? <Button label={turnOnFocus} loading={turnOn.isPending} onPress={() => turnOn.mutate(toggleUpdate(true))} /> : null}
    </View>
  );
}
