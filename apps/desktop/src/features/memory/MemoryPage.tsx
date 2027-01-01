import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import type { Fact, FactsPage, SettingsChange, TrialRule } from "@/api/types.ts";
import { CastTile, Icon, InitialsTile, useToast } from "@/design-system/index.ts";
import { WorkHeader, type WorkHeaderTabOption } from "@/design-system/primitives/WorkHeader.tsx";
import { WarmButton, WarmPage, WarmProgress, WarmTag } from "@/design-system/warm/Warm.tsx";
import { bytesToBase64DataUrl } from "@/features/fileViewer/fileViewerUtils.ts";
import { PREVIEW_FACTS } from "@/features/phase4PreviewData.ts";
import { SunMoonToggle } from "@/features/shell/SunMoonToggle.tsx";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { isTasksPluginEnabled, navigateToTasksRoute, TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import { useWarmDemo } from "@/state/warmDemo.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { W3_DEMO_MEMORY } from "./memoryDemo.ts";
import "./memory.css";

const EMPTY: FactsPage = { facts: [], lessons: [], trials: [] };
const DAY_MS = 86_400_000;

function categoryLabel(category: string): string {
  const c = category.trim();
  return c ? c[0]!.toUpperCase() + c.slice(1) : "Note";
}

/** Which day of its trial a habit is on, and how long the trial runs. */
export function trialDays(trial: Pick<TrialRule, "at" | "ends">, now = Date.now()): { day: number; total: number } {
  const start = Date.parse(trial.at);
  const end = Date.parse(trial.ends);
  const total = Number.isFinite(start) && Number.isFinite(end) && end > start ? Math.max(1, Math.round((end - start) / DAY_MS)) : 14;
  const day = Number.isFinite(start) ? Math.min(total, Math.max(1, Math.floor((now - start) / DAY_MS) + 1)) : 1;
  return { day, total };
}

function SectionHead({ title, note, trail }: { title: string; note: string; trail?: ReactNode }) {
  return (
    <div className="flex items-center gap-2.5">
      <b className="wk-sm">{title}</b>
      <span className="wk-xs wk-ft">{note}</span>
      {trail && <span className="ml-auto">{trail}</span>}
    </div>
  );
}

function ConfirmCard({
  id,
  text,
  from,
  onDrop,
  onKeep,
}: {
  id: string;
  text: string;
  from: string;
  onDrop?: () => void;
  onKeep?: () => void;
}) {
  return (
    <div className="wk-card w3-confirm" data-testid={`memory-confirm-${id}`}>
      <div className="min-w-0 flex-1">
        <div className="w3-mem-t">{text}</div>
        {from && <div className="wk-xs wk-ft">{from}</div>}
      </div>
      <WarmButton size="sm" onClick={onDrop}>
        Not true
      </WarmButton>
      <WarmButton size="sm" tone="sun" onClick={onKeep}>
        Keep it
      </WarmButton>
    </div>
  );
}

function LearnedRow(props: {
  id: number;
  role: "lead" | "coder" | "scout" | "everyday" | "guard";
  text: string;
  from: string;
  day: number;
  total: number;
  onDrop?: () => void;
  onKeep?: () => void;
}) {
  return (
    <div className="w3-learn" data-testid={`memory-trial-${props.id}`}>
      <CastTile role={props.role} size={32} radius={10} />
      <div className="min-w-0 flex-1">
        <div className="w3-mem-t">{props.text}</div>
        {props.from && <div className="wk-xs wk-ft">{props.from}</div>}
        <div className="mt-1.5 flex items-center gap-2">
          <div className="w-[140px]">
            <WarmProgress
              value={props.day / props.total}
              color="var(--eh-text)"
              label={`${props.text}, day ${props.day} of ${props.total}`}
            />
          </div>
          <span className="wk-xs wk-mt">
            Day {props.day} of {props.total}
          </span>
        </div>
      </div>
      <WarmButton size="sm" onClick={props.onDrop}>
        Drop
      </WarmButton>
      <WarmButton size="sm" tone="sun" onClick={props.onKeep}>
        Keep
      </WarmButton>
    </div>
  );
}

/**
 * Work › Memory (W3.4): what OpenSecond heard and wants confirmed, what it always keeps in mind, the habits it is
 * trying out, and your data. Live mode maps the facts page; anything the server does not send stays hidden.
 */
export function MemoryPage() {
  const store = useWorkspaceStoreApi();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const ownerName = useWorkspace((s) => s.ownerName);
  const demo = useWarmDemo();
  const { pushToast } = useToast();
  const isPreview = connectionMode === "preview";
  const [page, setPage] = useState<FactsPage>(() => (isPreview ? PREVIEW_FACTS : EMPTY));
  const [exporting, setExporting] = useState(false);

  const load = useCallback(async () => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      setPage(isPreview ? PREVIEW_FACTS : EMPTY);
      return;
    }
    setPage(await client.getFacts());
  }, [isPreview, store]);

  useEffect(() => {
    load().catch(() => undefined);
  }, [load]);

  /** Sends one memory change, or applies it locally in preview. */
  const apply = (patch: SettingsChange, local: (p: FactsPage) => FactsPage) => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      setPage(local);
      return;
    }
    client
      .applySettings(patch)
      .then(() => load())
      .catch((err: unknown) =>
        pushToast({ title: "Couldn’t update memory", description: err instanceof Error ? err.message : undefined, tone: "danger" }),
      );
  };

  const confirmFact = (id: string) =>
    apply({ factConfirm: id }, (p) => ({ ...p, facts: p.facts.map((f) => (f.id === id ? { ...f, pending: false } : f)) }));
  const dropFact = (id: string) => apply({ factDrop: id }, (p) => ({ ...p, facts: p.facts.filter((f) => f.id !== id) }));
  const keepTrial = (id: number) => apply({ trialKeep: id }, (p) => ({ ...p, trials: (p.trials ?? []).filter((t) => t.id !== id) }));
  const dropTrial = (id: number) => apply({ trialDrop: id }, (p) => ({ ...p, trials: (p.trials ?? []).filter((t) => t.id !== id) }));

  const openAboutYou = () => store.getState().navigate({ kind: "settings", pane: "aboutYou" });

  const exportAll = async () => {
    const bridge = getDesktopBridge();
    setExporting(true);
    try {
      const client = store.getState().getClient();
      if (!client || isPreview) {
        await bridge.files.saveFile({
          name: "opensecond-memory-export.json",
          text: JSON.stringify(page, null, 2),
          mimeType: "application/json",
          mode: "dialog",
        });
      } else {
        const bytes = await client.exportMemory();
        await bridge.files.saveFile({
          name: "opensecond-memory-export.zip",
          dataUrl: bytesToBase64DataUrl(bytes, "application/zip"),
          mimeType: "application/zip",
          mode: "dialog",
        });
      }
      pushToast({ title: "Exported your memory", tone: "success" });
    } catch (err) {
      pushToast({ title: "Export failed", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setExporting(false);
    }
  };

  const pending = useMemo(() => page.facts.filter((f) => f.pending), [page.facts]);
  const always = useMemo(
    () =>
      page.facts
        .filter((f) => !f.pending && f.category !== "people" && f.profile !== "hide")
        .sort((a, b) => Number(b.profile === "pin") - Number(a.profile === "pin"))
        .slice(0, 6),
    [page.facts],
  );
  const trials = page.trials ?? [];
  const lessons = page.lessons ?? [];

  const tasksEnabled = isTasksPluginEnabled();
  const workTabs: WorkHeaderTabOption<"goals" | "people" | "review" | "memory">[] = [
    ...(tasksEnabled ? [{ id: "goals" as const, label: "Goals" }] : []),
    { id: "people", label: "People" },
    ...(tasksEnabled ? [{ id: "review" as const, label: "Review" }] : []),
    { id: "memory", label: "Memory" },
  ];

  const header = (
    <WorkHeader
      active="memory"
      tabs={workTabs}
      onTabChange={(tab) => {
        if (tab === "people") store.getState().navigate({ kind: "people" });
        else if (tab === "goals") navigateToTasksRoute(store.getState().navigate, TASKS_ROUTE_IDS.goals);
        else if (tab === "review") navigateToTasksRoute(store.getState().navigate, TASKS_ROUTE_IDS.weekly);
      }}
      trailing={<SunMoonToggle />}
      action={
        <WarmButton
          size="sm"
          data-testid="memory-search"
          icon={<Icon name="search" aria-hidden="true" className="h-4 w-4" />}
          onClick={openAboutYou}
        >
          Search memory
        </WarmButton>
      }
    />
  );

  const waiting = demo ? W3_DEMO_MEMORY.confirm.length : pending.length;
  const factLine = (f: Fact) => (f.title && f.text && f.title !== f.text ? `${f.title}: ${f.text}` : f.text || f.title);

  return (
    <WarmPage testId="memory-page" look="w3.4">
      {header}
      <div className="wk-scroll">
        <div className="wk-pg">
          <div className="flex items-center gap-4">
            <InitialsTile name={ownerName || "You"} size={52} radius={26} />
            <div>
              <h1 className="wk-h1">Memory</h1>
              <p className="wk-sub mt-0.5">What OpenSecond knows about you, your people and your goals. Only you see this.</p>
            </div>
          </div>
          <div className="w3-mem">
            <div>
              <SectionHead
                title="Confirm"
                note="Heard from someone else. Kept only if you say so."
                trail={
                  waiting > 0 ? (
                    <WarmTag tone="sun" dot testId="memory-waiting">
                      {waiting} waiting
                    </WarmTag>
                  ) : undefined
                }
              />
              <div className="mt-2.5">
                {demo ? (
                  W3_DEMO_MEMORY.confirm.map((c) => <ConfirmCard key={c.id} id={c.id} text={c.text} from={c.from} />)
                ) : pending.length > 0 ? (
                  pending.map((f) => (
                    <ConfirmCard
                      key={f.id}
                      id={f.id}
                      text={factLine(f)}
                      from={f.from ? `From ${f.from}` : f.source}
                      onDrop={() => dropFact(f.id)}
                      onKeep={() => confirmFact(f.id)}
                    />
                  ))
                ) : (
                  <p className="wk-sm wk-mt">Nothing to check right now.</p>
                )}
              </div>

              <div className="mt-[22px]">
                <SectionHead
                  title="Always in mind"
                  note="Used in every chat"
                  trail={
                    <button type="button" className="wk-lnk" data-testid="memory-edit" onClick={openAboutYou}>
                      Edit
                    </button>
                  }
                />
              </div>
              <div className="wk-cw mt-2.5 px-4 py-0.5" data-testid="memory-always">
                {demo
                  ? W3_DEMO_MEMORY.always.map((a) => (
                      <div key={a.id} className="w3-aim">
                        <span>{a.label}</span>
                        <span>{a.text}</span>
                        <span>{a.pinned ? "Pinned" : ""}</span>
                      </div>
                    ))
                  : always.map((f) => (
                      <div key={f.id} className="w3-aim">
                        <span>{categoryLabel(f.category)}</span>
                        <span>{factLine(f)}</span>
                        <span>{f.profile === "pin" ? "Pinned" : ""}</span>
                      </div>
                    ))}
                {!demo && always.length === 0 && <p className="wk-sm wk-mt py-3">Tell OpenSecond about yourself and it shows here.</p>}
              </div>

              {(demo || trials.length > 0) && (
                <>
                  <div className="mt-[22px]">
                    <SectionHead title="Learned" note="Habits on a 14-day trial. Keep what works." />
                  </div>
                  <div className="wk-card mt-2.5 px-4 py-0.5">
                    {demo
                      ? W3_DEMO_MEMORY.learned.map((l) => (
                          <LearnedRow key={l.id} id={l.id} role={l.role} text={l.text} from={l.from} day={l.day} total={14} />
                        ))
                      : trials.map((t) => {
                          const { day, total } = trialDays(t);
                          return (
                            <LearnedRow
                              key={t.id}
                              id={t.id}
                              role="lead"
                              text={t.text}
                              from={t.said ? `From “${t.said}”` : ""}
                              day={day}
                              total={total}
                              onDrop={() => dropTrial(t.id)}
                              onKeep={() => keepTrial(t.id)}
                            />
                          );
                        })}
                  </div>
                </>
              )}
            </div>

            <div className="grid content-start gap-3.5">
              {(demo || lessons.length > 0 || pending.length > 0) && (
                <div className="wk-cw px-[18px] py-4" data-testid="memory-week">
                  <b className="wk-sm">This week</b>
                  <p className="wk-sm wk-mt mt-1">
                    {demo
                      ? W3_DEMO_MEMORY.week
                      : [
                          lessons.length > 0 ? `Learned ${lessons.length} new ${lessons.length === 1 ? "thing" : "things"}.` : "",
                          pending.length > 0 ? `${pending.length} ${pending.length === 1 ? "thing needs" : "things need"} a check.` : "",
                        ]
                          .filter(Boolean)
                          .join(" ")}
                  </p>
                </div>
              )}
              {demo && (
                <div className="wk-card px-[18px] py-3.5">
                  <b className="wk-sm">Each teammate’s notes</b>
                  <p className="wk-xs wk-ft">Private to that teammate unless you share</p>
                  <div className="mt-1.5">
                    {W3_DEMO_MEMORY.teammates.map((t) => (
                      <div key={t.role} className="w3-side-row">
                        <CastTile role={t.role} size={26} radius={8} />
                        <b className="flex-1">{t.name}</b>
                        <span className="wk-xs wk-ft">{t.notes} notes</span>
                      </div>
                    ))}
                  </div>
                </div>
              )}
              <div className="wk-card w3-data px-[18px] py-3.5">
                <b className="wk-sm">Your data</b>
                <button
                  type="button"
                  data-testid="memory-export"
                  disabled={exporting}
                  onClick={() => {
                    exportAll().catch(() => undefined);
                  }}
                >
                  {demo ? "Export everything (Markdown)" : exporting ? "Exporting…" : "Export everything"}
                </button>
                {demo ? (
                  <>
                    <button type="button">Never remember the {W3_DEMO_MEMORY.privateChat} chat</button>
                    <button type="button" className="ink">
                      Forget everything…
                    </button>
                  </>
                ) : (
                  <button type="button" className="ink" data-testid="memory-settings" onClick={openAboutYou}>
                    Manage in Settings…
                  </button>
                )}
              </div>
            </div>
          </div>
        </div>
      </div>
    </WarmPage>
  );
}
