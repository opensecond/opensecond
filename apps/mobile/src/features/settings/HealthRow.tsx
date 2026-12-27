import { useState } from "react";
import { Linking } from "react-native";
import { why } from "@/health/sharing";
import { inBackground } from "@/log";
import { healthStore, prefsStore } from "@/services";
import { useHealth, usePrefs } from "@/state/hooks";
import { ListRow, SectionDivider, Toggle } from "@/ui";
import { healthLine } from "./healthLine";
import { shouldShowHealthScopeSheet } from "./healthScope";
import { HealthScopeSheet } from "./HealthScopeSheet";

/** Share Health: whether this phone's daily Health summaries go to Ember, and when they last did. */
export function HealthRow({ leadingDivider = false }: { leadingDivider?: boolean } = {}) {
  const available = useHealth((s) => s.available);
  const on = useHealth((s) => s.on);
  const sending = useHealth((s) => s.sending);
  const sentAt = useHealth((s) => s.sentAt);
  const error = useHealth((s) => s.error);
  const explained = usePrefs((s) => s.healthScopeExplained);
  const [scopeOpen, setScopeOpen] = useState(false);

  if (!available) return null;

  const toggle = (next: boolean) => {
    if (shouldShowHealthScopeSheet(next, explained)) {
      setScopeOpen(true);
      return;
    }
    const health = healthStore.getState();
    inBackground(next ? health.turnOn() : health.turnOff(), "HealthRow: toggle");
  };

  const continueToHealthPrompt = () => {
    setScopeOpen(false);
    prefsStore.getState().setHealthScopeExplained();
    inBackground(healthStore.getState().turnOn(), "HealthRow: turnOn");
  };

  // Health never shows its sheet twice: once it was answered, access changes in the Health app, which the row opens.
  const blocked = on && error === why.empty;
  return (
    <>
      {leadingDivider ? <SectionDivider /> : null}
      <ListRow
        icon="heart-outline"
        title="Share Health"
        subtitle={healthLine(on, sending, sentAt, error)}
        onPress={blocked ? () => inBackground(Linking.openURL("x-apple-health://"), "HealthRow: openHealth") : undefined}
        trailing={<Toggle value={on} onChange={toggle} label="Share Health with your assistant" />}
      />
      <HealthScopeSheet visible={scopeOpen} onContinue={continueToHealthPrompt} onCancel={() => setScopeOpen(false)} />
    </>
  );
}
