import { useApplySettings, useOpenSecondState } from "@/state/queries";
import { ListRow, Section, Toggle } from "@/ui";

/** Configures whether chat rooms show the conversation context window indicator (`showContextIndicator`). */
export function ContextIndicatorSection() {
  const state = useOpenSecondState();
  const apply = useApplySettings();
  const shown = state.data?.showContextIndicator ?? true;
  const footer = apply.error
    ? `Not saved: ${apply.error.message}`
    : "Show conversation context window usage in channels. Syncs across devices.";

  return (
    <Section title="Context usage indicator" footer={footer}>
      <ListRow
        icon="speedometer-outline"
        title="Show in channels"
        subtitle={shown ? "Shown in each channel's ••• menu when context usage is available" : "Hidden in channels"}
        trailing={
          <Toggle value={shown} onChange={(next) => apply.mutate({ showContextIndicator: next })} label="Show context usage indicator" />
        }
      />
    </Section>
  );
}
