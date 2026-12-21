import { useApplySettings, useOpenSecondState } from "@/state/queries";
import { ListRow, Section, Toggle } from "@/ui";

/** Configures whether chat rooms show the conversation context window indicator (`showContextIndicator`). */
export function ContextIndicatorSection() {
  const state = useOpenSecondState();
  const apply = useApplySettings();
  const shown = state.data?.showContextIndicator ?? true;
  const footer = apply.error
    ? `Not saved: ${apply.error.message}`
    : "Show conversation context window usage in chat rooms. Syncs across devices.";

  return (
    <Section title="Context usage indicator" footer={footer}>
      <ListRow
        icon="speedometer-outline"
        title="Show in rooms"
        subtitle={shown ? "Shown in each room's ••• menu when context usage is available" : "Hidden in chat rooms"}
        trailing={
          <Toggle value={shown} onChange={(next) => apply.mutate({ showContextIndicator: next })} label="Show context usage indicator" />
        }
      />
    </Section>
  );
}
