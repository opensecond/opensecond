import { useCallback, useEffect, useState } from "react";
import type {
  MemoryConceptLinkKind,
  MemoryGraphResponse,
  MemoryGroundingResponse,
  MemoryRetentionOutcome,
  MemoryRetentionResponse,
  MemoryRevisionsResponse,
  SpaceView,
} from "@/api/types.ts";
import { Badge, Button, Checkbox, Input, SegmentedControl, Select, useToast, type BadgeTone } from "@/design-system/index.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

export type MemoryCognitionTab = "grounding" | "graph" | "retention";

const LINK_KINDS: { value: MemoryConceptLinkKind; label: string }[] = [
  { value: "requires", label: "requires" },
  { value: "solves", label: "solves" },
  { value: "contrasts_with", label: "contrasts with" },
  { value: "part_of", label: "part of" },
  { value: "extends", label: "extends" },
];

const REVIEW_OUTCOMES: { value: MemoryRetentionOutcome; label: string }[] = [
  { value: "boost", label: "Boost" },
  { value: "easy", label: "Easy" },
  { value: "good", label: "Good" },
  { value: "hard", label: "Hard" },
  { value: "again", label: "Again" },
  { value: "ignore", label: "Ignore" },
];

const statusTone = (status: string): BadgeTone => {
  if (status === "grounded" || status === "solid" || status === "conflict_resolved" || status === "reinforced") return "success";
  if (status === "low_trust" || status === "fading" || status === "due" || status === "contested" || status === "superseded") return "warn";
  if (status === "ungrounded" || status === "rejected_by_entrenchment") return "danger";
  return "neutral";
};

const pct = (v: number | null | undefined) => (typeof v === "number" && Number.isFinite(v) ? `${Math.round(v * 100)}%` : "—");

export interface MemoryCognitionPanelProps {
  tab: MemoryCognitionTab;
  spaceId?: number;
  spaces: readonly SpaceView[];
  onMutated: () => void;
}

/** Lazy inspector for Grounding/Revisions, Space-partitioned ConceptGraph, and FSRS-5 Retention. */
export default function MemoryCognitionPanel({ tab, spaceId, onMutated }: MemoryCognitionPanelProps) {
  const client = useWorkspace((s) => s.getClient());
  const { pushToast } = useToast();

  // Grounding & Revisions
  const [groundingFilter, setGroundingFilter] = useState("");
  const [revisionFilter, setRevisionFilter] = useState("");
  const [grounding, setGrounding] = useState<MemoryGroundingResponse | null>(null);
  const [revisions, setRevisions] = useState<MemoryRevisionsResponse | null>(null);
  const [resolvingId, setResolvingId] = useState<string | null>(null);

  // Concept Graph
  const [focusConcept, setFocusConcept] = useState("");
  const [maxHops, setMaxHops] = useState("1");
  const [graph, setGraph] = useState<MemoryGraphResponse | null>(null);
  const [fromConcept, setFromConcept] = useState("");
  const [fromTitle, setFromTitle] = useState("");
  const [toConcept, setToConcept] = useState("");
  const [toTitle, setToTitle] = useState("");
  const [linkKind, setLinkKind] = useState<MemoryConceptLinkKind>("requires");
  const [linkWeight, setLinkWeight] = useState("1.0");
  const [linkRationale, setLinkRationale] = useState("");
  const [linkShared, setLinkShared] = useState(false);

  // FSRS-5 Retention
  const [healthFilter, setHealthFilter] = useState("");
  const [belowOnly, setBelowOnly] = useState(false);
  const [retention, setRetention] = useState<MemoryRetentionResponse | null>(null);
  const [lastInterval, setLastInterval] = useState<Record<string, string>>({});

  const [error, setError] = useState<string | null>(null);

  const loadGrounding = useCallback(async () => {
    if (!client || typeof client.getMemoryGrounding !== "function" || typeof client.getMemoryRevisions !== "function") return;
    setError(null);
    try {
      const [g, r] = await Promise.all([
        client.getMemoryGrounding({ ...(groundingFilter ? { status: groundingFilter } : {}), limit: 30 }),
        client.getMemoryRevisions({ ...(revisionFilter ? { outcome: revisionFilter } : {}), limit: 30 }),
      ]);
      setGrounding(g);
      setRevisions(r);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not load grounding and revisions");
    }
  }, [client, groundingFilter, revisionFilter]);

  const loadGraph = useCallback(async () => {
    if (!client || typeof client.getMemoryGraph !== "function") return;
    setError(null);
    try {
      setGraph(
        await client.getMemoryGraph({
          ...(spaceId ? { spaceId } : {}),
          ...(focusConcept ? { conceptId: focusConcept, maxHops: Number(maxHops) || 1 } : {}),
        }),
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not load concept graph");
    }
  }, [client, focusConcept, maxHops, spaceId]);

  const loadRetention = useCallback(async () => {
    if (!client || typeof client.getMemoryRetention !== "function") return;
    setError(null);
    try {
      setRetention(
        await client.getMemoryRetention({
          ...(spaceId ? { spaceId } : {}),
          ...(healthFilter ? { health: healthFilter } : {}),
          ...(belowOnly ? { belowThreshold: true } : {}),
          limit: 50,
        }),
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not load retention items");
    }
  }, [belowOnly, client, healthFilter, spaceId]);

  useEffect(() => {
    if (tab === "grounding") loadGrounding().catch(() => undefined);
    if (tab === "graph") loadGraph().catch(() => undefined);
    if (tab === "retention") loadRetention().catch(() => undefined);
  }, [loadGraph, loadGrounding, loadRetention, tab]);

  const handleResolveConflict = async (conflictId: string, winningClaimId: string) => {
    if (!client) return;
    setResolvingId(`${conflictId}:${winningClaimId}`);
    try {
      await client.resolveMemoryConflict({ conflictId, winningClaimId });
      pushToast({ title: "Resolved memory conflict", tone: "success" });
      await loadGrounding();
      onMutated();
    } catch (err) {
      pushToast({ title: "Could not resolve conflict", description: err instanceof Error ? err.message : "", tone: "danger" });
    } finally {
      setResolvingId(null);
    }
  };

  const handleAddLink = async () => {
    if (!client || !fromConcept.trim() || !toConcept.trim()) return;
    try {
      await client.upsertMemoryGraphLink({
        fromConceptId: fromConcept.trim(),
        toConceptId: toConcept.trim(),
        kind: linkKind,
        weight: Math.min(2, Math.max(0.1, Number(linkWeight) || 1)),
        ...(linkRationale.trim() ? { rationale: linkRationale.trim() } : {}),
        ...(linkShared ? { shared: true } : spaceId ? { spaceId } : {}),
        ...(fromTitle.trim() ? { fromTitle: fromTitle.trim() } : {}),
        ...(toTitle.trim() ? { toTitle: toTitle.trim() } : {}),
      });
      setFromConcept("");
      setFromTitle("");
      setToConcept("");
      setToTitle("");
      setLinkRationale("");
      pushToast({ title: "Linked concepts", tone: "success" });
      await loadGraph();
      onMutated();
    } catch (err) {
      pushToast({ title: "Could not link concepts", description: err instanceof Error ? err.message : "", tone: "danger" });
    }
  };

  const handleReview = async (itemId: string, outcome: MemoryRetentionOutcome) => {
    if (!client) return;
    try {
      const res = await client.reviewMemoryRetention(itemId, { outcome, ...(spaceId ? { spaceId } : {}) });
      setRetention((cur) =>
        cur
          ? {
              ...cur,
              items: cur.items.map((it) => (it.itemId === itemId ? res.item : it)),
            }
          : cur,
      );
      setLastInterval((cur) => ({ ...cur, [itemId]: `Next ${res.nextIntervalDays.toFixed(1)}d (${res.rating})` }));
      onMutated();
    } catch (err) {
      pushToast({ title: "Review failed", description: err instanceof Error ? err.message : "", tone: "danger" });
    }
  };

  if (!client) return null;

  return (
    <div className="flex flex-col gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] p-3">
      {error && <p className="text-caption text-[var(--eh-danger)]">{error}</p>}

      {tab === "grounding" && (
        <div data-testid="memory-tab-grounding" className="flex flex-col gap-3">
          <div className="flex flex-wrap items-center gap-2">
            <div className="w-44">
              <Select
                label="Grounding status"
                value={groundingFilter}
                onChange={setGroundingFilter}
                options={[
                  { value: "", label: "All statuses" },
                  { value: "grounded", label: "grounded" },
                  { value: "low_trust", label: "low_trust" },
                  { value: "ungrounded", label: "ungrounded" },
                  { value: "held", label: "held" },
                  { value: "superseded", label: "superseded" },
                  { value: "contested", label: "contested" },
                ]}
              />
            </div>
            <div className="w-52">
              <Select
                label="Revision outcome"
                value={revisionFilter}
                onChange={setRevisionFilter}
                options={[
                  { value: "", label: "All outcomes" },
                  { value: "superseded", label: "superseded" },
                  { value: "conflict_resolved", label: "conflict_resolved" },
                  { value: "rejected_by_entrenchment", label: "rejected_by_entrenchment" },
                  { value: "contested", label: "contested" },
                ]}
              />
            </div>
          </div>

          {revisions && revisions.openConflicts.length > 0 && (
            <div data-testid="memory-open-conflicts" className="flex flex-col gap-2">
              <div className="text-caption font-semibold text-[var(--eh-text)]">Open Conflicts ({revisions.openConflicts.length})</div>
              {revisions.openConflicts.map((c) => (
                <div
                  key={c.conflictId}
                  className="flex flex-col gap-1.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] p-2.5"
                >
                  <div className="flex flex-wrap items-center gap-2 text-caption">
                    <span className="font-mono font-medium text-[var(--eh-text)]">{c.slotKey}</span>
                    <Badge tone="warn">{c.conflictId}</Badge>
                  </div>
                  {c.contenders.map((cont) => (
                    <div
                      key={cont.claimId}
                      className="flex flex-wrap items-center justify-between gap-2 rounded bg-[var(--eh-bg)] px-2 py-1.5 text-caption"
                    >
                      <div className="min-w-0 flex-1">
                        <span className="font-medium text-[var(--eh-text)]">{cont.value}</span>
                        <div className="flex flex-wrap items-center gap-1.5 text-micro text-[var(--eh-text-muted)]">
                          <Badge tone="neutral">{cont.authority}</Badge>
                          <span>{pct(cont.confidence)}</span>
                          {cont.sources.length > 0 && <span className="truncate">{cont.sources.join(", ")}</span>}
                        </div>
                      </div>
                      <Button
                        size="sm"
                        variant="secondary"
                        data-testid={`resolve-conflict-${c.conflictId}-${cont.claimId}`}
                        loading={resolvingId === `${c.conflictId}:${cont.claimId}`}
                        onClick={() => {
                          handleResolveConflict(c.conflictId, cont.claimId).catch(() => undefined);
                        }}
                      >
                        Accept claim
                      </Button>
                    </div>
                  ))}
                </div>
              ))}
            </div>
          )}

          <div data-testid="memory-grounding-list" className="flex flex-col gap-1.5">
            <div className="text-caption font-semibold text-[var(--eh-text)]">Grounding Provenance ({grounding?.receipts.length ?? 0})</div>
            {(grounding?.receipts ?? []).length === 0 ? (
              <p className="text-caption text-[var(--eh-text-faint)]">No grounding receipts match.</p>
            ) : (
              (grounding?.receipts ?? []).map((r) => (
                <div
                  key={r.receiptId}
                  className="flex flex-col gap-1 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-2.5 py-2 text-caption"
                >
                  <div className="flex flex-wrap items-center gap-1.5">
                    <span className="font-mono font-medium text-[var(--eh-text)]">{r.factId ?? r.claimId}</span>
                    <Badge tone={statusTone(r.groundingStatus)}>{r.groundingStatus}</Badge>
                    <Badge tone="neutral">{r.authority}</Badge>
                    <span className="text-[var(--eh-text-muted)]">{r.speaker}</span>
                    <span className="tabular-nums text-[var(--eh-text-muted)]">{pct(r.confidence)}</span>
                  </div>
                  <div className="text-[var(--eh-text)]">{r.value}</div>
                  <div className="font-mono text-micro text-[var(--eh-text-faint)]">
                    {r.slotKey} · {r.sourceRef}
                  </div>
                </div>
              ))
            )}
          </div>

          <div data-testid="memory-revisions-list" className="flex flex-col gap-1.5">
            <div className="text-caption font-semibold text-[var(--eh-text)]">
              Revision &amp; Supersession History ({revisions?.receipts.length ?? 0})
            </div>
            {(revisions?.receipts ?? []).length === 0 ? (
              <p className="text-caption text-[var(--eh-text-faint)]">No revision receipts match.</p>
            ) : (
              (revisions?.receipts ?? []).map((rev) => (
                <div
                  key={rev.receiptId}
                  className="flex flex-col gap-1 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-2.5 py-2 text-caption"
                >
                  <div className="flex flex-wrap items-center gap-1.5">
                    <Badge tone={statusTone(rev.outcome)}>{rev.outcome}</Badge>
                    <span className="font-mono font-medium text-[var(--eh-text)]">{rev.factId ?? rev.claimId}</span>
                    <Badge tone="neutral">{rev.authority}</Badge>
                    {rev.supersededBy && <span className="text-micro text-[var(--eh-text-muted)]">superseded by {rev.supersededBy}</span>}
                    {rev.supersededIds.length > 0 && (
                      <span className="text-micro text-[var(--eh-text-muted)]">replaces {rev.supersededIds.join(", ")}</span>
                    )}
                    {rev.incumbentId && <span className="text-micro text-[var(--eh-text-muted)]">kept {rev.incumbentId}</span>}
                  </div>
                  <div className="text-[var(--eh-text-muted)]">{rev.reason}</div>
                </div>
              ))
            )}
          </div>
        </div>
      )}

      {tab === "graph" && (
        <div data-testid="memory-tab-graph" className="flex flex-col gap-3">
          <div className="flex flex-wrap items-end gap-2">
            <SegmentedControl
              size="sm"
              aria-label="Neighborhood hops"
              value={maxHops}
              onChange={setMaxHops}
              options={["1", "2", "3", "4"].map((h) => ({ value: h, label: `${h} hop${h === "1" ? "" : "s"}` }))}
            />
            {focusConcept && (
              <Button size="sm" variant="ghost" onClick={() => setFocusConcept("")}>
                Clear focus ({focusConcept})
              </Button>
            )}
          </div>

          {graph?.hasPrerequisiteCycle && (
            <p className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-warn-soft)] px-2.5 py-1.5 text-caption text-[var(--eh-warn)]">
              Prerequisite cycle detected in visible concepts.
            </p>
          )}

          <div className="flex flex-col gap-1.5">
            <div className="text-caption font-semibold text-[var(--eh-text)]">Concepts ({graph?.nodes.length ?? 0})</div>
            {(graph?.nodes ?? []).map((n) => (
              <button
                key={n.conceptId}
                type="button"
                data-testid={`memory-graph-node-${n.conceptId}`}
                onClick={() => setFocusConcept(n.conceptId)}
                className="flex flex-col gap-1 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-2.5 py-2 text-left text-caption hover:border-[var(--eh-border)]"
              >
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className="font-medium text-[var(--eh-text)]">{n.title}</span>
                  <span className="font-mono text-micro text-[var(--eh-text-faint)]">{n.conceptId}</span>
                  <Badge tone="neutral">{n.shared ? "Shared" : n.scopeId}</Badge>
                  <Badge tone={statusTone(n.health)}>{n.health}</Badge>
                  <span className="tabular-nums text-[var(--eh-text-muted)]">{pct(n.retrievability)}</span>
                </div>
                {n.intuition && <div className="text-[var(--eh-text-muted)]">{n.intuition}</div>}
                {n.formalAnchor && <div className="font-mono text-micro text-[var(--eh-text-faint)]">{n.formalAnchor}</div>}
                {n.whereItBreaks && <div className="text-micro text-[var(--eh-text-muted)]">Breaks: {n.whereItBreaks}</div>}
                {!n.prerequisitesReady && n.unreadyPrerequisites.length > 0 && (
                  <div className="flex flex-wrap items-center gap-1 text-micro text-[var(--eh-warn)]">
                    <span>Unready prerequisites:</span>
                    {n.unreadyPrerequisites.map((p) => (
                      <Badge key={p} tone="warn">
                        {p}
                      </Badge>
                    ))}
                  </div>
                )}
              </button>
            ))}
          </div>

          <div data-testid="memory-graph-links" className="flex flex-col gap-1">
            <div className="text-caption font-semibold text-[var(--eh-text)]">Links ({graph?.links.length ?? 0})</div>
            {(graph?.links ?? []).map((l) => (
              <div
                key={`${l.fromConceptId}-${l.kind}-${l.toConceptId}-${l.scopeId}`}
                className="flex flex-wrap items-center gap-1.5 rounded border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-2.5 py-1.5 text-caption"
              >
                <span className="font-mono text-[var(--eh-text)]">{l.fromConceptId}</span>
                <Badge tone="neutral">{l.kind}</Badge>
                <span className="font-mono text-[var(--eh-text)]">{l.toConceptId}</span>
                <span className="text-micro text-[var(--eh-text-faint)]">w={l.weight.toFixed(1)}</span>
                {l.rationale && <span className="text-[var(--eh-text-muted)]">· {l.rationale}</span>}
              </div>
            ))}
          </div>

          <div
            data-testid="memory-graph-link-form"
            className="flex flex-col gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] p-2.5"
          >
            <div className="text-caption font-semibold text-[var(--eh-text)]">Link concepts</div>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              <Input
                label="From concept ID"
                inputSize="sm"
                monospace
                value={fromConcept}
                onChange={(e) => setFromConcept(e.target.value)}
                placeholder="e.g. systems/raft"
              />
              <Input label="From title (optional)" inputSize="sm" value={fromTitle} onChange={(e) => setFromTitle(e.target.value)} />
              <Input
                label="To concept ID"
                inputSize="sm"
                monospace
                value={toConcept}
                onChange={(e) => setToConcept(e.target.value)}
                placeholder="e.g. systems/quorums"
              />
              <Input label="To title (optional)" inputSize="sm" value={toTitle} onChange={(e) => setToTitle(e.target.value)} />
              <Select label="Kind" value={linkKind} onChange={(v) => setLinkKind(v)} options={LINK_KINDS} />
              <Input label="Weight (0.1–2.0)" inputSize="sm" value={linkWeight} onChange={(e) => setLinkWeight(e.target.value)} />
            </div>
            <Input label="Rationale (optional)" inputSize="sm" value={linkRationale} onChange={(e) => setLinkRationale(e.target.value)} />
            <div className="flex flex-wrap items-center justify-between gap-2">
              <Checkbox label="Shared across Spaces" checked={linkShared} onCheckedChange={setLinkShared} />
              <Button
                size="sm"
                variant="secondary"
                disabled={!fromConcept.trim() || !toConcept.trim()}
                onClick={() => {
                  handleAddLink().catch(() => undefined);
                }}
              >
                Add link
              </Button>
            </div>
          </div>
        </div>
      )}

      {tab === "retention" && (
        <div data-testid="memory-tab-retention" className="flex flex-col gap-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-3">
              <div className="w-36">
                <Select
                  label="Health"
                  value={healthFilter}
                  onChange={setHealthFilter}
                  options={[
                    { value: "", label: "All" },
                    { value: "due", label: "due" },
                    { value: "fading", label: "fading" },
                    { value: "solid", label: "solid" },
                    { value: "new", label: "new" },
                  ]}
                />
              </div>
              <div className="pt-4">
                <Checkbox label="Below priority floor only" checked={belowOnly} onCheckedChange={setBelowOnly} />
              </div>
            </div>
            {retention && (
              <div className="flex items-center gap-1.5 text-caption">
                <Badge tone="neutral">{retention.total} items</Badge>
                <Badge tone={retention.dueCount > 0 ? "warn" : "neutral"}>{retention.dueCount} due</Badge>
                <Badge tone={retention.belowThresholdCount > 0 ? "warn" : "neutral"}>{retention.belowThresholdCount} below floor</Badge>
              </div>
            )}
          </div>

          {(retention?.items ?? []).length === 0 ? (
            <p className="text-caption text-[var(--eh-text-faint)]">No retention items match.</p>
          ) : (
            (retention?.items ?? []).map((item) => (
              <div
                key={item.itemId}
                data-testid={`memory-retention-item-${item.itemId}`}
                className="flex flex-col gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] p-2.5 text-caption"
              >
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className="font-medium text-[var(--eh-text)]">{item.title}</span>
                  <Badge tone="neutral">{item.shared ? "Shared" : item.scopeId}</Badge>
                  <Badge tone={statusTone(item.health)}>{item.health}</Badge>
                  {item.belowThreshold && <Badge tone="warn">Below floor</Badge>}
                  <span className="tabular-nums text-[var(--eh-text-muted)]">
                    R {pct(item.retrievability)} / floor {pct(item.priorityFloor)}
                  </span>
                  {item.stabilityDays != null && <span className="text-[var(--eh-text-muted)]">S {item.stabilityDays.toFixed(1)}d</span>}
                  {item.difficulty != null && <span className="text-[var(--eh-text-muted)]">D {item.difficulty.toFixed(1)}</span>}
                  <span className="text-micro text-[var(--eh-text-faint)]">
                    {item.reviewCount} rev · {item.lapses} lapses
                    {item.overdueDays > 0 ? ` · ${item.overdueDays.toFixed(1)}d overdue` : ""}
                  </span>
                </div>
                <div className="flex flex-wrap items-center gap-1.5">
                  {REVIEW_OUTCOMES.map((o) => (
                    <Button
                      key={o.value}
                      size="sm"
                      variant="ghost"
                      onClick={() => {
                        handleReview(item.itemId, o.value).catch(() => undefined);
                      }}
                    >
                      {o.label}
                    </Button>
                  ))}
                  {lastInterval[item.itemId] && (
                    <span className="ml-auto text-micro text-[var(--eh-text-muted)]">{lastInterval[item.itemId]}</span>
                  )}
                </div>
              </div>
            ))
          )}
        </div>
      )}
    </div>
  );
}
