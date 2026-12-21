import { useEffect, useState } from "react";
import { CastTile, Icon, type TeammateRole } from "@/design-system/index.ts";
import { WarmButton, WarmCheck, WarmDot, WarmSeg, WarmTag } from "@/design-system/warm/Warm.tsx";
import { useArtifactBlob } from "./MediaGallery.tsx";
import "./tasksW4.css";

/** One picture of a round: a real image or video, or in the preview the frame's wireframe of a screen. */
export interface W4Screen {
  key: string;
  /** "01 Plans · yearly switch". */
  caption: string;
  /** Where its picture is (a thumbnail for a video); fetched the way the gallery fetches it. */
  src?: string | null;
  /** Its file name, for the fetched copy. */
  name?: string;
  /** A video with no thumbnail shows a play mark. */
  video?: boolean;
  mock?: "plans" | "faq";
}

export interface W4Round {
  key: string;
  n: number;
  /** "Two-column compare"; the round's short name, when it has one. */
  name?: string | null;
  latest: boolean;
  /** When it came. */
  at?: string;
  screens: readonly W4Screen[];
  /** "2 screens · yesterday". */
  meta: string;
}

export interface W4Plan {
  done: number;
  total: number;
  steps: readonly { key: string; title: string; done: boolean }[];
}

export interface W4Ask {
  /** "Waiting on you · 8:40 AM". */
  label: string;
  question: string;
  yes: string;
  onYes: () => void;
  changes?: string;
  onChanges?: () => void;
}

/** What the open task shows beside the list (W4.1). */
export interface W4DetailModel {
  id: string;
  /** "Northstar · #launch". */
  where?: string | null;
  status?: { label: string; tone: "sun" | "ok" | "neutral" } | null;
  /** "Round 3 published 8:40 AM · 3 rounds". */
  published?: string | null;
  title: string;
  message?: { who: string; role: TeammateRole; at: string; text: string } | null;
  rounds: readonly W4Round[];
  ask?: W4Ask | null;
  plan?: W4Plan | null;
  onOpenChat?: (() => void) | null;
  onOpenTask: () => void;
}

function MockScreen({ kind, size }: { kind: "plans" | "faq"; size: "big" | "small" }) {
  const small = size === "small";
  const bar = (
    <div className="tw-mock-bar">
      <i className="ink" style={{ width: small ? 6 : 10, height: small ? 6 : 10, borderRadius: "50%" }} />
      <i style={{ width: small ? 30 : 60, height: 4 }} />
      <span className="flex-1" />
      <i className="pill" style={{ width: small ? 36 : 70, height: small ? 8 : 14 }} />
    </div>
  );
  if (kind === "faq") {
    return (
      <div className="tw-mock" aria-hidden="true">
        {bar}
        {[62, 48, 70, 55, 40].map((w) => (
          <div key={w} className="tw-mock-line">
            <i style={{ width: `${w}%`, height: 4 }} />
          </div>
        ))}
      </div>
    );
  }
  const col = (on: boolean, i: number) => (
    <div key={i} className={on ? "tw-mock-col on" : "tw-mock-col"}>
      <i style={{ height: small ? 3 : 5, width: "50%" }} />
      <i className="ink" style={{ height: small ? 5 : 9, width: "70%" }} />
      <i style={{ height: 3, width: "90%" }} />
      <i style={{ height: 3, width: "80%" }} />
      <i style={{ height: 3, width: "85%" }} />
      <i className={on ? "ink pill" : "pill"} style={{ height: small ? 7 : 12, width: "100%", marginTop: small ? 3 : 6 }} />
    </div>
  );
  return (
    <div className="tw-mock" aria-hidden="true">
      {bar}
      {!small && (
        <div className="tw-mock-sw">
          <span>
            <i />
            <i />
          </span>
        </div>
      )}
      <div className="tw-mock-cols">{[false, true, false].map(col)}</div>
    </div>
  );
}

function Screen({ screen, size, onOpen }: { screen: W4Screen; size: "big" | "small"; onOpen: () => void }) {
  const url = useArtifactBlob(screen.src ?? null, screen.name ?? screen.caption);
  return (
    <div>
      <button type="button" className={`tw-shot ${size}`} aria-label={`See ${screen.caption} full size`} onClick={onOpen}>
        {url ? (
          <img src={url} alt="" loading="lazy" />
        ) : screen.mock ? (
          <MockScreen kind={screen.mock} size={size} />
        ) : (
          <span className="grid h-full place-items-center text-[var(--eh-text-faint)]">
            <Icon name={screen.video ? "play" : "image-plus"} className="h-5 w-5" aria-hidden="true" />
          </span>
        )}
      </button>
      <div className="tw-cap">{screen.caption}</div>
    </div>
  );
}

function RoundThumb({ round }: { round: W4Round }) {
  const first = round.screens.find((s) => s.src);
  const url = useArtifactBlob(first?.src ?? null, first?.name ?? round.key);
  return (
    <span className="tw-thumb" aria-hidden="true">
      {url ? (
        <img src={url} alt="" loading="lazy" />
      ) : (
        <>
          <i />
          <i />
          <i />
        </>
      )}
    </span>
  );
}

/**
 * The open task beside the list (W4.1): where it lives and whether it waits on you, its title and the teammate's last
 * word, its result rounds (the newest large, older ones superseded below), and what it needs from you next to its plan.
 */
export function TasksW4Detail({ model }: { model: W4DetailModel }) {
  const latest = model.rounds.find((r) => r.latest) ?? model.rounds[model.rounds.length - 1] ?? null;
  const [roundKey, setRoundKey] = useState<string | null>(latest?.key ?? null);
  useEffect(() => setRoundKey(latest?.key ?? null), [model.id, latest?.key]);
  const shown = model.rounds.find((r) => r.key === roundKey) ?? latest;
  const newestFirst = [...model.rounds].sort((a, b) => b.n - a.n);
  const others = newestFirst.filter((r) => r.key !== shown?.key);
  const previous = shown ? newestFirst.find((r) => r.n < shown.n) : undefined;
  const [first, ...rest] = shown?.screens ?? [];

  return (
    <section data-testid="tasks-detail" data-task={model.id} aria-label={model.title} className="tw-detail">
      <div className="tw-top">
        {model.where && <span className="wk-sm wk-mt">{model.where}</span>}
        {model.status && (
          <WarmTag tone={model.status.tone} dot={model.status.tone !== "neutral"} testId="tasks-detail-status">
            {model.status.label}
          </WarmTag>
        )}
        {model.published && <span className="wk-xs wk-ft">{model.published}</span>}
        <span className="wk-fl" />
        {model.onOpenChat && (
          <WarmButton
            size="sm"
            data-testid="tasks-detail-open-chat"
            icon={<Icon name="message" className="h-4 w-4" aria-hidden="true" />}
            onClick={model.onOpenChat}
          >
            Open in chat
          </WarmButton>
        )}
      </div>
      <h1>
        <button type="button" data-testid="tasks-detail-title" className="tw-title" onClick={model.onOpenTask}>
          {model.title}
        </button>
      </h1>
      {model.message && (
        <div className="tw-msg" data-testid="tasks-detail-message">
          <CastTile role={model.message.role} size={30} radius={9} />
          <p>
            <b>{model.message.who}</b> <span className="wk-ft wk-xs">{model.message.at}</span>
            <br />
            {model.message.text}
          </p>
        </div>
      )}

      {shown && model.rounds.length > 0 && (
        <>
          <div className="tw-rounds-h">
            <div className="flex items-center gap-2.5">
              <b className="wk-sm">Result rounds</b>
              <WarmSeg
                label="Result rounds"
                testId="tasks-rounds"
                value={shown.key}
                onChange={setRoundKey}
                options={newestFirst.map((r) => ({ id: r.key, label: r.latest ? `Round ${r.n} · Latest` : `Round ${r.n}` }))}
              />
            </div>
            {previous && (
              <button type="button" className="wk-lnk" data-testid="tasks-rounds-compare" onClick={model.onOpenTask}>
                Compare with Round {previous.n}
              </button>
            )}
          </div>
          {first && (
            <div className={rest.length > 0 ? "tw-shots" : "tw-shots one"} data-testid="tasks-round-screens">
              <Screen screen={first} size="big" onOpen={model.onOpenTask} />
              {rest.length > 0 && (
                <div className="tw-side">
                  {rest.slice(0, 2).map((s) => (
                    <Screen key={s.key} screen={s} size="small" onOpen={model.onOpenTask} />
                  ))}
                </div>
              )}
            </div>
          )}
          {others.length > 0 && (
            <div className="mt-2.5" data-testid="tasks-rounds-older">
              {others.map((r) => (
                <button key={r.key} type="button" className="tw-old" onClick={() => setRoundKey(r.key)}>
                  <RoundThumb round={r} />
                  <span className="min-w-0 flex-1">
                    <span className="wk-sm block font-medium">
                      Round {r.n}
                      {r.name ? ` · ${r.name}` : ""}
                    </span>
                    <span className="wk-xs wk-ft block">{r.meta}</span>
                  </span>
                  <span className="wk-xs wk-ft">{r.latest ? "Latest" : "Superseded"}</span>
                  <Icon name="chevron-right" className="h-4 w-4 text-[var(--eh-text-faint)]" aria-hidden="true" />
                </button>
              ))}
            </div>
          )}
        </>
      )}

      {(model.ask || model.plan) && (
        <div className={model.ask && model.plan ? "tw-pair" : "tw-pair grid-cols-1!"}>
          {model.ask && (
            <div className="tw-ask" data-testid="tasks-detail-ask">
              <span className="wk-meta wk-mt inline-flex items-center gap-[7px] font-medium">
                <WarmDot tone="sun" />
                {model.ask.label}
              </span>
              <div className="tw-ask-q">{model.ask.question}</div>
              <div className="mt-3 flex items-center gap-2">
                <WarmButton tone="sun" size="sm" data-testid="tasks-detail-yes" onClick={model.ask.onYes}>
                  {model.ask.yes}
                </WarmButton>
                {model.ask.changes && model.ask.onChanges && (
                  <WarmButton size="sm" data-testid="tasks-detail-changes" onClick={model.ask.onChanges}>
                    {model.ask.changes}
                  </WarmButton>
                )}
              </div>
            </div>
          )}
          {model.plan && (
            <div className="wk-card tw-plan" data-testid="tasks-detail-plan">
              <div className="flex items-center justify-between">
                <b className="wk-sm">Plan</b>
                <span className="wk-xs wk-ft">
                  {model.plan.done} of {model.plan.total}
                </span>
              </div>
              {model.plan.steps.map((step) => (
                <div key={step.key} className={step.done ? "tw-step" : "tw-step todo"}>
                  <WarmCheck checked={step.done} label={step.title} />
                  <span className="min-w-0 truncate">{step.title}</span>
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </section>
  );
}
