import { useEffect, useMemo, useState } from "react";
import { CastTile, Icon, TEAMMATE_CAST, useToast } from "@/design-system/index.ts";
import { WarmDot, WarmLabel, WarmSelect, WarmSettingRow, WarmSwitch } from "@/design-system/warm/Warm.tsx";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import type { LockSnapshot } from "@/shared/ipc.ts";
import { loadQuietHours, saveQuietHours, type QuietHoursConfig } from "@/state/quietHours.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { W6Section } from "./W6Parts.tsx";
import type { W6CastMember, W6Decision, W6DecisionRow } from "./w6Model.ts";

const DECISIONS: readonly { value: W6Decision; label: string }[] = [
  { value: "ask", label: "Ask me" },
  { value: "allow", label: "Allow" },
  { value: "never", label: "Never" },
];

const LOCK_AFTER = [
  { value: "60000", label: "1 minute" },
  { value: "300000", label: "5 minutes" },
  { value: "900000", label: "15 minutes" },
  { value: "1800000", label: "30 minutes" },
] as const;

/** "22:00" → "10:00 PM". */
export function clockLabel(hhmm: string): string {
  const [h, m] = hhmm.split(":").map((x) => Number.parseInt(x, 10));
  if (!Number.isFinite(h) || !Number.isFinite(m)) return hhmm;
  const d = new Date(2026, 0, 1, h, m);
  return d.toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" });
}

const QUIET_RANGES = [
  { start: "22:00", end: "07:00" },
  { start: "21:00", end: "07:00" },
  { start: "23:00", end: "08:00" },
] as const;

/** Who is on the team: the Lead, then every teammate, each with the character that draws it. */
export function useCastStrip(demoCast: readonly W6CastMember[] | null): W6CastMember[] {
  const agents = useWorkspace((s) => s.state?.agents);
  return useMemo(() => {
    if (demoCast) return [...demoCast];
    const rows: W6CastMember[] = [{ id: "main", role: "lead", name: "Lead", what: "Plans and asks" }];
    for (const a of agents ?? []) {
      if (a.id === "main" || !a.enabled) continue;
      const role = castRoleFor(a);
      rows.push({
        id: a.id,
        role,
        name: a.name,
        what: (a.pendingApprovals ?? 0) > 0 ? `${a.pendingApprovals} waiting` : TEAMMATE_CAST[role].label,
      });
    }
    return rows.slice(0, 6);
  }, [agents, demoCast]);
}

/**
 * W6.5 Teammates & approvals beside Privacy and Notifications. The locked rows are the product's own rules; app lock and
 * quiet hours are the real settings. Per-teammate decisions and the notification kinds are drawn only in the preview
 * until the server stores them.
 */
export function W6TeammatesPrivacy({
  decisions,
  cast,
  demo,
}: {
  decisions: readonly W6DecisionRow[] | null;
  cast: readonly W6CastMember[];
  demo: boolean;
}) {
  const bridge = useMemo(() => getDesktopBridge(), []);
  const { pushToast } = useToast();
  const [lock, setLock] = useState<LockSnapshot | null>(null);
  const [quiet, setQuiet] = useState<QuietHoursConfig>(() =>
    demo ? { ...loadQuietHours(), enabled: true, start: "22:00", end: "07:00" } : loadQuietHours(),
  );
  const [picks, setPicks] = useState<Record<string, W6Decision>>({});
  const [waiting, setWaiting] = useState("always");
  const [finished, setFinished] = useState("badge");
  const [previews, setPreviews] = useState(false);

  const [demoLock, setDemoLock] = useState({ enabled: true, lockOnHide: true, idleTimeoutMs: 900_000 });

  useEffect(() => {
    if (demo) return undefined;
    let live = true;
    bridge.lock
      .getStatus()
      .then((snap) => {
        if (live) setLock(snap);
      })
      .catch(() => undefined);
    const off = bridge.lock.onChange((next) => {
      if (live) setLock(next);
    });
    return () => {
      live = false;
      off();
    };
  }, [bridge, demo]);

  const lockPrefs = (patch: Partial<{ enabled: boolean; lockOnHide: boolean; idleTimeoutMs: number }>) => {
    if (demo) {
      setDemoLock((d) => ({ ...d, ...patch }));
      return;
    }
    bridge.lock
      .updatePrefs(patch)
      .then((next) => setLock(next))
      .catch((err: unknown) =>
        pushToast({ title: "Could not update app lock", description: err instanceof Error ? err.message : "Error", tone: "danger" }),
      );
  };
  const updateQuiet = (next: QuietHoursConfig) => setQuiet(demo ? next : saveQuietHours(next));

  const lockOn = demo ? demoLock.enabled : (lock?.enabled ?? false);
  const idle = String(demo ? demoLock.idleTimeoutMs : (lock?.idleTimeoutMs ?? 300_000));
  const hideOn = demo ? demoLock.lockOnHide : (lock?.lockOnHide ?? true);
  const range = `${quiet.start}-${quiet.end}`;
  const ranges = QUIET_RANGES.some((r) => `${r.start}-${r.end}` === range)
    ? QUIET_RANGES
    : [{ start: quiet.start, end: quiet.end }, ...QUIET_RANGES];

  return (
    <div className="w6-cols" data-testid="w6-teammates-privacy">
      <div>
        <W6Section title="Teammates & approvals" detail="What needs your yes, for every teammate." testId="w6-approvals">
          <WarmLabel className="mt-1 mb-1 flex justify-between">
            <span>Always asks you</span>
            <span className="normal-case tracking-normal font-medium">Locked</span>
          </WarmLabel>
          <div className="wk-card wk-rows">
            {["Paying or moving money", "Deleting files or messages"].map((t) => (
              <WarmSettingRow
                key={t}
                title={t}
                control={
                  <span className="w6-locked">
                    <Icon name="lock" aria-hidden="true" className="h-3.5 w-3.5" />
                    Always
                  </span>
                }
              />
            ))}
          </div>
          {decisions && (
            <>
              <WarmLabel className="mt-3.5 mb-1">You decide</WarmLabel>
              <div className="wk-card wk-rows" data-testid="w6-decisions">
                {decisions.map((d) => (
                  <WarmSettingRow
                    key={d.id}
                    title={d.title}
                    detail={d.detail}
                    control={
                      <WarmSelect
                        label={d.title}
                        value={picks[d.id] ?? d.value}
                        onChange={(v) => setPicks((p) => ({ ...p, [d.id]: v }))}
                        options={DECISIONS}
                      />
                    }
                  />
                ))}
              </div>
            </>
          )}
          {cast.length > 0 && (
            <div className="wk-card w6-cast" data-testid="w6-cast">
              {cast.map((c) => (
                <div key={c.id}>
                  <CastTile role={c.role} size={38} radius={12} />
                  <b>{c.name}</b>
                  <span className="w6-cast-what">{c.what}</span>
                </div>
              ))}
            </div>
          )}
        </W6Section>
      </div>

      <div>
        <W6Section title="Privacy" detail="Lock the app and keep things private." testId="w6-privacy" id="w6-privacy">
          <div className="wk-card wk-rows">
            <WarmSettingRow
              title={lock?.biometricAvailable || demo ? "Lock with Touch ID" : "Lock the app"}
              detail="When you open the app and after you're away"
              control={<WarmSwitch checked={lockOn} onChange={(enabled) => lockPrefs({ enabled })} label="Lock the app" testId="w6-lock" />}
            />
            <WarmSettingRow
              title="Lock after"
              control={
                <WarmSelect
                  label="Lock after"
                  value={idle}
                  disabled={!lockOn}
                  onChange={(v) => lockPrefs({ idleTimeoutMs: Number(v) })}
                  options={LOCK_AFTER}
                />
              }
            />
            <WarmSettingRow
              title="Hide the window in the app switcher"
              detail="Blanks the screen when OpenSecond is hidden"
              control={
                <WarmSwitch
                  checked={hideOn}
                  disabled={!lockOn}
                  onChange={(lockOnHide) => lockPrefs({ lockOnHide })}
                  label="Hide the window in the app switcher"
                />
              }
            />
          </div>
        </W6Section>

        <W6Section title="Notifications" detail="When teammates may interrupt you." testId="w6-notifications" id="w6-notifications">
          <div className="wk-card wk-rows">
            {demo && (
              <>
                <WarmSettingRow
                  lead={<WarmDot tone="sun" ring />}
                  title="Waiting for your yes"
                  detail="Always, even in quiet hours"
                  control={
                    <WarmSelect
                      label="Waiting for your yes"
                      value={waiting}
                      onChange={setWaiting}
                      options={[
                        { value: "always", label: "Always" },
                        { value: "awake", label: "Outside quiet hours" },
                      ]}
                    />
                  }
                />
                <WarmSettingRow
                  title="Finished tasks"
                  control={
                    <WarmSelect
                      label="Finished tasks"
                      value={finished}
                      onChange={setFinished}
                      options={[
                        { value: "badge", label: "Badge only" },
                        { value: "banner", label: "Banner" },
                        { value: "off", label: "Off" },
                      ]}
                    />
                  }
                />
                <WarmSettingRow
                  title="Show message previews"
                  control={<WarmSwitch checked={previews} onChange={setPreviews} label="Show message previews" />}
                />
              </>
            )}
            <WarmSettingRow
              title="Quiet hours"
              detail="No check-ins or sounds"
              control={
                <>
                  <WarmSelect
                    label="Quiet hours"
                    value={range}
                    disabled={!quiet.enabled}
                    onChange={(v) => {
                      const [start, end] = v.split("-");
                      if (start && end) updateQuiet({ ...quiet, start, end });
                    }}
                    options={ranges.map((r) => ({ value: `${r.start}-${r.end}`, label: `${clockLabel(r.start)} – ${clockLabel(r.end)}` }))}
                  />
                  <WarmSwitch
                    checked={quiet.enabled}
                    onChange={(enabled) => updateQuiet({ ...quiet, enabled })}
                    label="Quiet hours on"
                    testId="w6-quiet"
                  />
                </>
              }
            />
          </div>
        </W6Section>
      </div>
    </div>
  );
}
