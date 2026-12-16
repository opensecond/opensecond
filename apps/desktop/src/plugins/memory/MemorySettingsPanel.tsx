import { useState } from "react";
import type { MemoryConfigUpdateRequest, MemoryProfileResponse } from "@/api/types.ts";
import { Badge, Button, Icon } from "@/design-system/index.ts";
import { PluginSettingsCard } from "@/plugins/PluginSettingsKit.tsx";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { refreshMemorySummary, setMemoryConfigInCache, useMemorySummary } from "./memorySummaryCache.ts";

/** Lazy `settings.panel` card inside Settings -> Connections displaying Memory & Retrieval telemetry. */
export function MemorySettingsPanel({ plugin, events }: PluginSlotComponentProps) {
  const client = useWorkspace((s) => s.getClient());
  const { summary, loading } = useMemorySummary(events);
  const [previewing, setPreviewing] = useState(false);
  const [profilePreview, setProfilePreview] = useState<MemoryProfileResponse | null>(null);

  const applyConfigToggle = (patch: MemoryConfigUpdateRequest) => async () => {
    if (!client) return;
    setMemoryConfigInCache(await client.updateMemoryConfig(patch));
    await refreshMemorySummary(client);
  };

  const handlePreviewProfile = async () => {
    if (!client) return;
    setPreviewing(true);
    try {
      setProfilePreview(await client.getMemoryProfile({ persistSnapshot: false }));
    } finally {
      setPreviewing(false);
    }
  };

  return (
    <PluginSettingsCard
      testId="memory-settings-panel"
      icon="layers"
      plugin={plugin}
      loading={loading}
      togglesDisabled={!client || !summary}
      onRefresh={() => {
        if (client) refreshMemorySummary(client).catch(() => undefined);
      }}
      headerActions={
        <Button
          size="sm"
          variant="secondary"
          loading={previewing}
          disabled={!client}
          iconLeft={<Icon name="file-search" className="h-3.5 w-3.5" />}
          onClick={() => {
            handlePreviewProfile().catch(() => undefined);
          }}
        >
          Preview profile
        </Button>
      }
      kpis={[
        { label: "Confirmed Facts", value: summary ? `${summary.facts.confirmed} / ${summary.facts.total}` : "—" },
        { label: "Learning Rules", value: summary ? `${summary.learning.lessons} + ${summary.learning.activeTrials}` : "—" },
        { label: "Recall Index", value: summary ? summary.recall.indexedDocs : "—" },
        { label: "Active Cues", value: summary ? `${summary.cuesCount} (${summary.contextFramesServed} served)` : "—" },
      ]}
      toggles={[
        {
          key: "turnContext",
          label: "Turn-context injection",
          description: "Inject active memory cues and matched facts cleanly within the turn budget.",
          checked: summary?.config.turnContextEnabled ?? true,
          onToggle: (turnContextEnabled) => applyConfigToggle({ turnContextEnabled })(),
        },
        {
          key: "afterTurn",
          label: "After-turn observation",
          description: "Record turn summaries and correction signals without blocking turn delivery.",
          checked: summary?.config.afterTurnLearningEnabled ?? true,
          onToggle: (afterTurnLearningEnabled) => applyConfigToggle({ afterTurnLearningEnabled })(),
        },
        {
          key: "signalObs",
          label: "Inbound signal tracking",
          description: "Refresh fact cache on fact updates and log high-urgency memory signals.",
          checked: summary?.config.signalObservationEnabled ?? true,
          onToggle: (signalObservationEnabled) => applyConfigToggle({ signalObservationEnabled })(),
        },
        {
          key: "autoMatch",
          label: "Auto-match confirmed facts",
          description: "Match confirmed, non-sensitive facts by title or keywords on turn start.",
          checked: summary?.config.autoMatchFacts ?? true,
          onToggle: (autoMatchFacts) => applyConfigToggle({ autoMatchFacts })(),
        },
      ]}
      badges={
        summary
          ? [
              { key: "budget", label: `Budget: ${summary.config.contextTokenBudget} tok`, tone: "accent" },
              ...(summary.facts.pending > 0
                ? [{ key: "pending", label: `Pending facts: ${summary.facts.pending}`, tone: "warn" as const }]
                : []),
              ...(summary.facts.tombstones > 0
                ? [{ key: "tombstones", label: `Forgotten: ${summary.facts.tombstones}`, tone: "neutral" as const }]
                : []),
            ]
          : []
      }
    >
      {profilePreview && (
        <div
          data-testid="memory-profile-preview"
          className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] p-2.5"
        >
          <div className="flex items-center justify-between gap-2">
            <span className="text-caption font-semibold text-[var(--eh-text)]">Owner Profile ({profilePreview.day})</span>
            <Badge tone="accent">{profilePreview.estimatedTokens} tok</Badge>
          </div>
          <pre className="mt-1.5 max-h-36 overflow-auto whitespace-pre-wrap text-caption leading-relaxed text-[var(--eh-text-muted)]">
            {profilePreview.profileMarkdown || "No eligible facts yet."}
          </pre>
        </div>
      )}
    </PluginSettingsCard>
  );
}

export default MemorySettingsPanel;
