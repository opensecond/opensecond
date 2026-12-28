import { Suspense, lazy, useState } from "react";
import { formatMemoryActiveCuesKpi, formatMemoryFactsKpi, formatMemoryLearningKpi } from "@opensecond/ext-memory/model";
import type { MemoryConfigUpdateRequest, MemoryProfileResponse } from "@/api/types.ts";
import { Badge, Button, Icon, SegmentedControl, Select } from "@/design-system/index.ts";
import { PluginSettingsCard } from "@/plugins/PluginSettingsKit.tsx";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import type { MemoryCognitionTab } from "./MemoryCognitionPanel.tsx";
import { refreshMemorySummary, setMemoryConfigInCache, useMemorySummary } from "./memorySummaryCache.ts";

const LazyMemoryCognitionPanel = lazy(() => import("./MemoryCognitionPanel.tsx"));

/** Lazy `settings.panel` card inside Settings -> Connections displaying Memory & Cognition controls. */
export function MemorySettingsPanel({ plugin, events }: PluginSlotComponentProps) {
  const client = useWorkspace((s) => s.getClient());
  const spaces = useWorkspace((s) => s.spaces);
  const { summary, loading } = useMemorySummary(events);
  const [previewing, setPreviewing] = useState(false);
  const [profilePreview, setProfilePreview] = useState<MemoryProfileResponse | null>(null);
  const [spaceFilter, setSpaceFilter] = useState("");
  const [activeTab, setActiveTab] = useState<MemoryCognitionTab | "">("");

  const numericSpaceId = spaceFilter ? Number(spaceFilter) : undefined;
  const nonAgentSpaces = spaces.filter((s) => s.id !== 1 && s.kind !== "agent");

  const applyConfigToggle = (patch: MemoryConfigUpdateRequest) => async () => {
    if (!client) return;
    setMemoryConfigInCache(await client.updateMemoryConfig(patch));
    await refreshMemorySummary(client);
  };

  const handlePreviewProfile = async () => {
    if (!client) return;
    setPreviewing(true);
    try {
      setProfilePreview(
        await client.getMemoryProfile({
          persistSnapshot: false,
          ...(numericSpaceId !== undefined ? { spaceId: numericSpaceId } : {}),
        }),
      );
    } finally {
      setPreviewing(false);
    }
  };

  const cognition = summary?.cognition;
  const mnemonic = summary?.mnemonic;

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
        <div className="flex flex-wrap items-center gap-2">
          {nonAgentSpaces.length > 0 && (
            <div data-testid="memory-space-select" className="w-36">
              <Select
                value={spaceFilter}
                onChange={setSpaceFilter}
                options={[
                  { value: "", label: "All Spaces" },
                  { value: "1", label: "Personal Space" },
                  ...nonAgentSpaces.map((s) => ({ value: String(s.id), label: s.name })),
                ]}
              />
            </div>
          )}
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
        </div>
      }
      kpis={[
        { label: "Confirmed Facts", value: summary ? formatMemoryFactsKpi(summary.facts) : "—" },
        { label: "Learning Rules", value: summary ? formatMemoryLearningKpi(summary.learning) : "—" },
        { label: "Recall Index", value: summary ? summary.recall.indexedDocs : "—" },
        { label: "Active Cues", value: summary ? formatMemoryActiveCuesKpi(summary) : "—" },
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
        ...(summary?.config.autoMatchEpisodes !== undefined
          ? [
              {
                key: "autoMatchEpisodes",
                label: "Auto-match past episodes",
                description: "Recall relevant excerpts from prior rooms and sessions on turn start.",
                checked: summary.config.autoMatchEpisodes,
                onToggle: (autoMatchEpisodes: boolean) => applyConfigToggle({ autoMatchEpisodes })(),
              },
            ]
          : []),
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
              ...((summary.facts.superseded ?? 0) > 0
                ? [{ key: "superseded", label: `Superseded: ${summary.facts.superseded}`, tone: "neutral" as const }]
                : []),
              ...(cognition && cognition.openConflicts > 0
                ? [{ key: "conflicts", label: `Open conflicts: ${cognition.openConflicts}`, tone: "warn" as const }]
                : []),
              ...(mnemonic
                ? [{ key: "concepts", label: `Concepts: ${mnemonic.concepts} · Links: ${mnemonic.links}`, tone: "neutral" as const }]
                : []),
              ...(mnemonic && mnemonic.dueItems > 0
                ? [{ key: "due", label: `FSRS-5 due: ${mnemonic.dueItems}`, tone: "warn" as const }]
                : []),
              ...(mnemonic?.hasPrerequisiteCycle ? [{ key: "cycle", label: "Prerequisite cycle", tone: "danger" as const }] : []),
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

      {client && (
        <div className="flex flex-col gap-2.5 border-t border-[var(--eh-border-subtle)] pt-3">
          <div data-testid="memory-cognition-tabs" className="flex flex-wrap items-center gap-2">
            <SegmentedControl
              size="sm"
              aria-label="Inspect Memory & Cognition"
              value={activeTab}
              onChange={(val) => setActiveTab(val)}
              options={[
                { value: "", label: "Summary" },
                { value: "grounding", label: "Grounding & Revisions" },
                { value: "graph", label: "Concept Graph" },
                { value: "retention", label: "FSRS-5 Retention" },
              ]}
            />
          </div>
          {activeTab && (
            <Suspense fallback={null}>
              <LazyMemoryCognitionPanel
                tab={activeTab}
                spaceId={numericSpaceId}
                spaces={spaces}
                onMutated={() => {
                  refreshMemorySummary(client).catch(() => undefined);
                }}
              />
            </Suspense>
          )}
        </div>
      )}
    </PluginSettingsCard>
  );
}

export default MemorySettingsPanel;
