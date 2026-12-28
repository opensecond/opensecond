import { useState } from "react";
import {
  countBriefingsPendingReviews,
  formatBriefingsActivePrepsLabel,
  formatBriefingsLastNightlyLabel,
} from "@opensecond/ext-briefings/model";
import type { BriefingsConfigUpdateRequest, BriefingsDigestResponse } from "@/api/types.ts";
import { Badge, Button, Icon } from "@/design-system/index.ts";
import { PluginSettingsCard } from "@/plugins/PluginSettingsKit.tsx";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { refreshBriefingsSummary, setBriefingsConfigInCache, useBriefingsSummary } from "./briefingsSummaryCache.ts";

/** Lazy `settings.panel` card inside Settings -> Connections displaying Briefings schedule and digest. */
export function BriefingsSettingsPanel({ plugin, events }: PluginSlotComponentProps) {
  const client = useWorkspace((s) => s.getClient());
  const { summary, loading } = useBriefingsSummary(events);
  const [generating, setGenerating] = useState(false);
  const [digestPreview, setDigestPreview] = useState<BriefingsDigestResponse | null>(null);

  const applyConfigToggle = (patch: BriefingsConfigUpdateRequest) => async () => {
    if (!client) return;
    setBriefingsConfigInCache(await client.updateBriefingsConfig(patch));
    await refreshBriefingsSummary(client);
  };

  const handleGenerateDigest = async () => {
    if (!client) return;
    setGenerating(true);
    try {
      setDigestPreview(await client.generateBriefingsDigest({ kind: "morning_brief", persist: true }));
      await refreshBriefingsSummary(client);
    } finally {
      setGenerating(false);
    }
  };

  const pendingReviews = summary ? countBriefingsPendingReviews(summary) : null;
  const lastNightlyLabel = summary ? formatBriefingsLastNightlyLabel(summary.config) : null;

  return (
    <PluginSettingsCard
      testId="briefings-settings-panel"
      icon="sparkles"
      plugin={plugin}
      loading={loading}
      togglesDisabled={!client || !summary}
      onRefresh={() => {
        if (client) refreshBriefingsSummary(client).catch(() => undefined);
      }}
      headerActions={
        <Button
          size="sm"
          variant="secondary"
          loading={generating}
          disabled={!client}
          iconLeft={<Icon name="file-text" className="h-3.5 w-3.5" />}
          onClick={() => {
            handleGenerateDigest().catch(() => undefined);
          }}
        >
          Generate digest
        </Button>
      }
      kpis={[
        { label: "Active Preps", value: summary ? formatBriefingsActivePrepsLabel(summary) : "—" },
        { label: "Upcoming Meetings", value: summary ? summary.upcomingMeetingsCount : "—" },
        { label: "Pending Reviews", value: pendingReviews ?? "—" },
        { label: "Report Mode Hits", value: summary ? summary.reportDigest.totalNoted : "—" },
      ]}
      toggles={[
        {
          key: "meetingPrep",
          label: "Automatic meeting prep",
          description: "Queue an assistant prep task ~1 hour before timed meetings.",
          checked: summary?.config.meetingPrepEnabled ?? true,
          onToggle: (meetingPrepEnabled) => applyConfigToggle({ meetingPrepEnabled })(),
        },
        {
          key: "nightly",
          label: "Nightly memory review",
          description: "Promote quiet trial rules and prepare weekly review cards at 03:30.",
          checked: summary?.config.nightlyReviewEnabled ?? true,
          onToggle: (nightlyReviewEnabled) => applyConfigToggle({ nightlyReviewEnabled })(),
        },
        {
          key: "report",
          label: "Auth report-mode digest",
          description: "Summarize deduplicated unauthenticated peers seen in report mode.",
          checked: summary?.config.reportDigestEnabled ?? true,
          onToggle: (reportDigestEnabled) => applyConfigToggle({ reportDigestEnabled })(),
        },
      ]}
      badges={lastNightlyLabel ? [{ key: "lastNightly", label: lastNightlyLabel, tone: "accent" }] : []}
    >
      {digestPreview && (
        <div
          data-testid="briefings-digest-preview"
          className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] p-2.5"
        >
          <div className="flex items-center justify-between gap-2">
            <span className="text-caption font-semibold text-[var(--eh-text)]">{digestPreview.title}</span>
            <Badge tone="accent">{digestPreview.kind}</Badge>
          </div>
          <pre className="mt-1.5 max-h-36 overflow-auto whitespace-pre-wrap text-caption leading-relaxed text-[var(--eh-text-muted)]">
            {digestPreview.markdown}
          </pre>
        </div>
      )}
    </PluginSettingsCard>
  );
}

export default BriefingsSettingsPanel;
