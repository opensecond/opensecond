import { useMemo, useState } from "react";
import type { AreaFinding, AreaNode, AreaState, AreaTree } from "@/api/types.ts";
import { Badge, Select, cn, Icon } from "@/design-system/index.ts";
import { formatShortDay } from "./DeadlinePopover.tsx";

export type AreaFilterStage = "all" | "needs_you" | "working" | "not_started" | "done";
export type AreaFilterOwner = "all" | "owner" | "assistant";

export interface AreaTreeViewProps {
  area: AreaTree;
  stageFilter: AreaFilterStage;
  ownerFilter: AreaFilterOwner;
  scheduledIds: ReadonlySet<number>;
  onOpenTask: (taskId: number) => void;
}

export function AreaStageIcon({ state, scheduled = false }: { state: AreaState; scheduled?: boolean }) {
  if (state === "done") return <Icon name="check-circle" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-success)]" />;
  if (state === "needs_you") return <Icon name="hand" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text)]" />;
  if (scheduled) return <Icon name="clock" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-info)]" />;
  if (state === "working") return <Icon name="circle-dot" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-info)]" />;
  return <Icon name="circle" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" />;
}

const FINDING_ORDER = ["not_landed", "partly", "unchecked", "landed", "superseded"] as const;

const FINDING_META: Record<(typeof FINDING_ORDER)[number], { label: string; meaning: string }> = {
  not_landed: { label: "Not landed", meaning: "Finding still has no fix on disk or requires follow-up." },
  partly: { label: "Partly landed", meaning: "Partially addressed; remaining sub-checks still open." },
  unchecked: { label: "Not verified yet", meaning: "Awaiting post-change verification scan." },
  landed: { label: "Landed", meaning: "Verified resolved in the codebase." },
  superseded: { label: "Superseded", meaning: "Replaced by a newer architecture or scan." },
};

function FindingIcon({ landed }: { landed: string }) {
  switch (landed) {
    case "not_landed":
      return <Icon name="circle-x" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-danger)]" />;
    case "partly":
      return <Icon name="circle-dashed" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-warn)]" />;
    case "unchecked":
      return <Icon name="circle-help" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-muted)]" />;
    case "landed":
      return <Icon name="check-circle" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-success)]" />;
    default:
      return <Icon name="redo" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-muted)]" />;
  }
}

/** Unwraps `(area)` placeholder wrapper nodes into flat child items when nested. */
export function unwrapAreaNodes(nodes: readonly AreaNode[]): AreaNode[] {
  const out: AreaNode[] = [];
  for (const node of nodes) {
    const kids = node.kids ?? [];
    if (node.title.trim().endsWith("(area)") && kids.length > 0) {
      out.push(...unwrapAreaNodes(kids));
    } else {
      out.push(node);
    }
  }
  return out;
}

function matchesNodeFilter(node: AreaNode, stageFilter: AreaFilterStage, ownerFilter: AreaFilterOwner): boolean {
  const stageOk = stageFilter === "all" || node.state === stageFilter;
  const ownerOk = ownerFilter === "all" || (ownerFilter === "assistant" ? node.owner === "assistant" : node.owner !== "assistant");
  return stageOk && ownerOk;
}

function filterTree(nodes: readonly AreaNode[], stageFilter: AreaFilterStage, ownerFilter: AreaFilterOwner): AreaNode[] {
  const out: AreaNode[] = [];
  for (const node of nodes) {
    const kids = filterTree(node.kids ?? [], stageFilter, ownerFilter);
    if (matchesNodeFilter(node, stageFilter, ownerFilter) || kids.length > 0) {
      out.push({ ...node, kids });
    }
  }
  return out;
}

function TreeItemRow({
  node,
  depth,
  scheduledIds,
  onOpenTask,
}: {
  node: AreaNode;
  depth: number;
  scheduledIds: ReadonlySet<number>;
  onOpenTask: (taskId: number) => void;
}) {
  return (
    <div className="flex flex-col">
      <button
        type="button"
        onClick={() => onOpenTask(node.id)}
        style={{ paddingLeft: `${10 + depth * 18}px` }}
        className="flex items-start gap-2 rounded-[var(--eh-radius-row)] py-1.5 pr-2.5 text-left transition-colors hover:bg-[var(--eh-hover)]"
      >
        <span className="mt-0.5">
          <AreaStageIcon state={node.state} scheduled={scheduledIds.has(node.id)} />
        </span>
        <div className="min-w-0 flex-1">
          <div className={cn("text-list", node.state === "done" ? "text-[var(--eh-text-faint)] line-through" : "text-[var(--eh-text)]")}>
            {node.title}
          </div>
          {node.action && <div className="mt-0.5 text-caption font-medium text-[var(--eh-text)]">{node.action}</div>}
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {node.findings && node.findings.open > 0 && (
            <Badge tone="warn" variant="soft">
              {node.findings.open} finding{node.findings.open === 1 ? "" : "s"}
            </Badge>
          )}
          {node.due && <span className="text-micro tabular-nums text-[var(--eh-text-muted)]">{formatShortDay(node.due)}</span>}
          <span className="font-mono text-micro text-[var(--eh-text-faint)]">E-{node.id}</span>
        </div>
      </button>
      {(node.kids ?? []).map((kid) => (
        <TreeItemRow key={kid.id} node={kid} depth={depth + 1} scheduledIds={scheduledIds} onOpenTask={onOpenTask} />
      ))}
    </div>
  );
}

/** Hierarchical area tree lane with `(area)` unwrapping and expandable 5-state Findings ledger. */
export function AreaTreeView({ area, stageFilter, ownerFilter, scheduledIds, onOpenTask }: AreaTreeViewProps) {
  const [findingsOpen, setFindingsOpen] = useState(false);
  const [doneOpen, setDoneOpen] = useState(false);
  const [scanFilter, setScanFilter] = useState<string>("all");

  const counts = useMemo(() => area.counts ?? { done: 0, working: 0, needsYou: 0, notStarted: 0, total: 0 }, [area.counts]);
  const findings = useMemo(
    () =>
      area.findings ?? {
        total: 0,
        landed: 0,
        partly: 0,
        notLanded: 0,
        superseded: 0,
        unchecked: 0,
        open: 0,
        unlanded: [],
      },
    [area.findings],
  );
  const unlanded = useMemo(() => findings.unlanded ?? [], [findings.unlanded]);

  const unwrapped = useMemo(() => unwrapAreaNodes(area.tree ?? []), [area.tree]);
  const filtered = useMemo(() => filterTree(unwrapped, stageFilter, ownerFilter), [unwrapped, stageFilter, ownerFilter]);
  const openNodes = useMemo(() => filtered.filter((n) => n.state !== "done"), [filtered]);
  const doneNodes = useMemo(() => filtered.filter((n) => n.state === "done"), [filtered]);

  const scans = useMemo(() => {
    const map = new Map<number, string>();
    for (const f of unlanded) {
      map.set(f.scan, f.scanTitle);
    }
    return [...map.entries()].map(([id, title]) => ({ value: String(id), label: title }));
  }, [unlanded]);

  const groupedFindings = useMemo(() => {
    const visible = scanFilter === "all" ? unlanded : unlanded.filter((f) => String(f.scan) === scanFilter);
    const byKind = new Map<string, AreaFinding[]>();
    for (const f of visible) {
      const list = byKind.get(f.landed) ?? [];
      list.push(f);
      byKind.set(f.landed, list);
    }
    return byKind;
  }, [unlanded, scanFilter]);

  const totalItems = counts.done + counts.working + counts.needsYou + counts.notStarted;
  const openFindingsCount = findings.notLanded + findings.partly + findings.unchecked;

  if (stageFilter !== "all" && openNodes.length === 0 && doneNodes.length === 0) {
    return null;
  }

  return (
    <div
      data-testid={`area-lane-${area.id}`}
      className="flex flex-col gap-1.5 rounded-[12px] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] p-3"
    >
      <div className="flex items-center justify-between gap-2 px-1">
        <div className="flex min-w-0 items-center gap-2">
          <AreaStageIcon state={area.state} />
          <h3 className="truncate text-list font-semibold text-[var(--eh-text)]">{area.name}</h3>
          {area.about && <span className="hidden truncate text-caption text-[var(--eh-text-faint)] md:inline">· {area.about}</span>}
        </div>
        <div className="flex shrink-0 items-center gap-2">
          {openFindingsCount > 0 && (
            <Badge tone="warn" variant="soft">
              {openFindingsCount} open finding{openFindingsCount === 1 ? "" : "s"}
            </Badge>
          )}
          <span className="text-caption tabular-nums text-[var(--eh-text-faint)]">
            {counts.done}/{totalItems}
          </span>
        </div>
      </div>

      {openNodes.length > 0 && (
        <div className="flex flex-col">
          {openNodes.map((node) => (
            <TreeItemRow key={node.id} node={node} depth={0} scheduledIds={scheduledIds} onOpenTask={onOpenTask} />
          ))}
        </div>
      )}

      {findings.total > 0 && (
        <div className="mt-1 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-2.5 py-2">
          <button
            type="button"
            onClick={() => setFindingsOpen((v) => !v)}
            className="flex w-full items-center justify-between gap-2 text-left text-caption font-medium text-[var(--eh-text)]"
          >
            <span className="flex items-center gap-2">
              <Icon name="file-search" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />
              <span>Findings</span>
              <span className="flex items-center gap-2 text-micro tabular-nums text-[var(--eh-text-muted)]">
                {findings.notLanded > 0 && <span>{findings.notLanded} not landed</span>}
                {findings.partly > 0 && <span>{findings.partly} partly</span>}
                {findings.unchecked > 0 && <span>{findings.unchecked} unchecked</span>}
                {findings.landed > 0 && <span>{findings.landed} landed</span>}
              </span>
            </span>
            {findingsOpen ? (
              <Icon name="chevron-down" className="h-3.5 w-3.5 text-[var(--eh-text-faint)]" />
            ) : (
              <Icon name="chevron-right" className="h-3.5 w-3.5 text-[var(--eh-text-faint)]" />
            )}
          </button>

          {findingsOpen && (
            <div className="mt-2.5 flex flex-col gap-2.5 border-t border-[var(--eh-border-subtle)] pt-2.5">
              <div className="grid grid-cols-1 gap-1 text-micro text-[var(--eh-text-faint)] sm:grid-cols-2">
                {FINDING_ORDER.map((key) => (
                  <div key={key} className="flex items-center gap-1.5">
                    <FindingIcon landed={key} />
                    <span className="font-medium text-[var(--eh-text-muted)]">{FINDING_META[key].label}:</span>
                    <span className="truncate">{FINDING_META[key].meaning}</span>
                  </div>
                ))}
              </div>

              {scans.length > 1 && (
                <div className="max-w-[240px]">
                  <Select options={[{ value: "all", label: "Scan: Every scan" }, ...scans]} value={scanFilter} onChange={setScanFilter} />
                </div>
              )}

              {FINDING_ORDER.map((kind) => {
                const countMap: Record<(typeof FINDING_ORDER)[number], number> = {
                  not_landed: findings.notLanded,
                  partly: findings.partly,
                  unchecked: findings.unchecked,
                  landed: findings.landed,
                  superseded: findings.superseded,
                };
                const totalForKind = countMap[kind];
                if (totalForKind === 0) return null;
                const rows = groupedFindings.get(kind) ?? [];
                return (
                  <div key={kind} className="flex flex-col gap-1">
                    <div className="flex items-center gap-1.5 text-caption font-semibold text-[var(--eh-text-muted)]">
                      <FindingIcon landed={kind} />
                      <span>{FINDING_META[kind].label}</span>
                      <span className="tabular-nums text-[var(--eh-text-faint)]">({totalForKind})</span>
                    </div>
                    {rows.length === 0 ? (
                      <div className="pl-5 text-caption text-[var(--eh-text-faint)]">Counted, not listed here</div>
                    ) : (
                      rows.map((f) => (
                        <button
                          key={f.id}
                          type="button"
                          onClick={() => onOpenTask(f.id)}
                          className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-sm)] px-2 py-1 text-left transition-colors hover:bg-[var(--eh-hover)]"
                        >
                          <div className="min-w-0 flex-1">
                            <div className="truncate text-caption text-[var(--eh-text)]">{f.title}</div>
                            <div className="text-micro text-[var(--eh-text-faint)]">{f.scanTitle}</div>
                          </div>
                          {f.fixedBy && (
                            <Badge tone={f.fixedByStatus === "waiting" ? "accent" : "neutral"} variant="soft">
                              Fixed by E-{f.fixedBy}
                            </Badge>
                          )}
                        </button>
                      ))
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      )}

      {doneNodes.length > 0 && (
        <div className="pt-1">
          <button
            type="button"
            onClick={() => setDoneOpen((v) => !v)}
            className="flex items-center gap-1.5 px-1 text-caption font-medium text-[var(--eh-text-faint)] hover:text-[var(--eh-text)]"
          >
            {doneOpen ? <Icon name="chevron-down" className="h-3 w-3" /> : <Icon name="chevron-right" className="h-3 w-3" />}
            <span>{doneNodes.length} done</span>
          </button>
          {doneOpen && (
            <div className="mt-1 flex flex-col">
              {doneNodes.map((node) => (
                <TreeItemRow key={node.id} node={node} depth={0} scheduledIds={scheduledIds} onOpenTask={onOpenTask} />
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
