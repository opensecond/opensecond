import { useState, type ReactNode } from "react";
import type { ChromeProfile } from "@/api/types.ts";
import { Icon, InitialsTile } from "@/design-system/index.ts";
import { WarmButton, WarmDot, WarmLabel, WarmSelect, WarmSettingRow, WarmSwitch } from "@/design-system/warm/Warm.tsx";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { W6Section, W6Status, W6Tile } from "./W6Parts.tsx";
import type { W6ChromeProfile, W6ModelsChrome } from "./w6Model.ts";

const PROFILE_STATUS = {
  paired: { tone: "ok", label: "Paired" },
  update: { tone: "sun", label: "Needs update" },
  offline: { tone: "quiet", label: "Not connected" },
} as const;

/** The Chrome profiles the server knows, and whether any of them needs the newer extension. */
export function chromeFromServer(profiles: readonly ChromeProfile[]): Pick<W6ModelsChrome, "profiles" | "updateNotice"> {
  const rows: W6ChromeProfile[] = profiles.map((p) => ({
    id: String(p.id),
    name: p.label || p.name,
    detail: [p.email, p.machine].filter(Boolean).join(" · ") || "Chrome",
    state: p.outdated ? "update" : p.connected ? "paired" : "offline",
  }));
  const stale = profiles.find((p) => p.outdated);
  return {
    profiles: rows,
    updateNotice: stale
      ? {
          title: `Extension update needed on ${stale.label || stale.name}`,
          detail: stale.version
            ? `Version ${stale.version} is installed. The newer one adds take-over and hand-back.`
            : "A newer extension adds take-over and hand-back.",
        }
      : undefined,
  };
}

/**
 * W6.4 Models & Chrome profiles: which model does each job and which space uses what, beside the Chrome profiles your
 * teammates may use. `modelsFallback` draws the Models column when the server has no per-job models to show.
 */
export function W6ModelsChromeView({
  model,
  modelsFallback,
  chromeMore,
  stacked,
}: {
  model: W6ModelsChrome;
  /** One column: the live Models pane is too wide to share a row. */
  stacked?: boolean;
  modelsFallback?: ReactNode;
  chromeMore?: ReactNode;
}) {
  const store = useWorkspaceStoreApi();
  const [choices, setChoices] = useState<Record<string, string>>({});
  const [sites, setSites] = useState(model.sites);
  const [askNew, setAskNew] = useState(true);
  const [handBack, setHandBack] = useState(true);
  const openChromeSetup = () => store.getState().navigate({ kind: "appConnect", app: "chrome" });

  const models =
    model.models.length > 0 ? (
      <>
        <W6Section title="Models" detail="Which kind of model does each job." testId="w6-models">
          <div className="wk-card wk-rows">
            {model.models.map((m) => (
              <WarmSettingRow
                key={m.id}
                lead={<W6Tile logo={m.logo} />}
                title={m.title}
                detail={m.detail}
                control={
                  <WarmSelect
                    label={m.title}
                    value={choices[m.id] ?? m.choice}
                    onChange={(v) => setChoices((c) => ({ ...c, [m.id]: v }))}
                    options={m.choices.map((c) => ({ value: c, label: c }))}
                  />
                }
              />
            ))}
          </div>
          <div className="w6-hint">
            <Icon name="lock" aria-hidden="true" className="h-4 w-4 shrink-0 self-start" />
            <span>
              Each task uses the AI account of its space, so Calico work never spends your Personal plan. Accounts and usage live in{" "}
              <b>Apps › AI</b>.
            </span>
          </div>
        </W6Section>
        {model.spaces.length > 0 && (
          <W6Section title="Which space uses what" detail="Set once per space; teammates follow it.">
            <div className="wk-card wk-rows">
              {model.spaces.map((s) => (
                <WarmSettingRow
                  key={s.id}
                  lead={<InitialsTile name={s.name} size={30} radius={9} />}
                  title={s.name}
                  detail={s.detail}
                  control={s.most ? <W6Status tone="ok">{s.share}</W6Status> : <span className="wk-tg strong">{s.share}</span>}
                />
              ))}
            </div>
          </W6Section>
        )}
      </>
    ) : (
      <W6Section title="Models" detail="Which AI accounts your teammates think with." testId="w6-models">
        {modelsFallback}
      </W6Section>
    );

  return (
    <div className={stacked ? "flex flex-col gap-[22px]" : "w6-cols"} data-testid="w6-models-chrome">
      <div>{models}</div>
      <div>
        <W6Section
          title="Chrome profiles"
          detail="Your own browser, with your sign-ins, one profile at a time."
          testId="w6-chrome"
          id="w6-chrome"
          action={
            <WarmButton size="sm" icon={<Icon name="plus" className="h-3.5 w-3.5" />} onClick={openChromeSetup}>
              Add profile
            </WarmButton>
          }
        >
          {model.updateNotice && (
            <div className="wk-cw mb-3 flex items-center gap-3 px-3.5 py-3" data-testid="w6-chrome-update">
              <WarmDot tone="sun" ring />
              <div className="min-w-0 flex-1">
                <b className="text-tab">{model.updateNotice.title}</b>
                <p className="wk-meta wk-mt">{model.updateNotice.detail}</p>
              </div>
              <WarmButton size="sm" onClick={openChromeSetup}>
                Update
              </WarmButton>
            </div>
          )}
          {model.profiles.length > 0 ? (
            <div className="wk-card wk-rows">
              {model.profiles.map((p) => (
                <WarmSettingRow
                  key={p.id}
                  testId={`w6-chrome-profile-${p.id}`}
                  lead={<W6Tile logo="chrome" />}
                  title={p.name}
                  detail={p.detail}
                  control={<W6Status tone={PROFILE_STATUS[p.state].tone}>{PROFILE_STATUS[p.state].label}</W6Status>}
                />
              ))}
            </div>
          ) : (
            <p className="wk-meta wk-mt">No Chrome profile is paired yet. Add one so teammates can use your browser.</p>
          )}
          {sites.length > 0 && (
            <>
              <WarmLabel className="mt-4 mb-2">Sites it may use on {model.sitesFor}</WarmLabel>
              <div className="flex flex-wrap gap-[7px]">
                {sites.map((site) => (
                  <span key={site} className="wk-chip !h-[30px]">
                    {site}
                    <button
                      type="button"
                      aria-label={`Remove ${site}`}
                      className="grid place-items-center"
                      onClick={() => setSites((s) => s.filter((x) => x !== site))}
                    >
                      <Icon name="x" aria-hidden="true" className="h-3 w-3" />
                    </button>
                  </span>
                ))}
                <button type="button" className="wk-chip dash !h-[30px]">
                  <Icon name="plus" aria-hidden="true" className="h-3 w-3" />
                  Add site
                </button>
              </div>
              <div className="wk-card wk-rows mt-3.5">
                <WarmSettingRow
                  title="Ask before it opens a new site"
                  detail="Sites not on the list need your OK the first time"
                  control={<WarmSwitch checked={askNew} onChange={setAskNew} label="Ask before it opens a new site" />}
                />
                <WarmSettingRow
                  title="Hand back at a sign-in or payment"
                  detail="It stops and waits for you to take over"
                  control={<WarmSwitch checked={handBack} onChange={setHandBack} label="Hand back at a sign-in or payment" />}
                />
              </div>
            </>
          )}
          {chromeMore}
        </W6Section>
      </div>
    </div>
  );
}
