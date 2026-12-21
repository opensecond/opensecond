import { useEffect, useState } from "react";
import type { Density, ThemeChange, ThemePage } from "@/design-system/theme/types.ts";
import { useTheme, useToast } from "@/design-system/index.ts";
import { WarmSelect, WarmSettingRow, WarmSwitch } from "@/design-system/warm/Warm.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { THEME_OPTIONS, ThemeTile } from "../ThemeTile.tsx";
import { W6Section } from "./W6Parts.tsx";

const GREETINGS = ["Weekdays at 7:30 AM", "Every day at 7:30 AM", "Weekdays at 8:30 AM", "Off"] as const;

/**
 * W6.3 Assistant & look: the assistant's name, whether it is on duty, what sending mid-turn does, then Morning, Evening
 * or Follow the sun, density and motion. Every control here is the real setting.
 */
export function W6AssistantLook({ onSyncServerTheme, demo }: { onSyncServerTheme: (page: ThemePage) => void; demo: boolean }) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const preview = useWorkspace((s) => s.connectionMode === "preview");
  const busySendMode = useWorkspace((s) => s.busySendMode);
  const { choice, scheme, density, reducedMotion, setAppearance, setDensity, setReducedMotion } = useTheme();
  const serverName = state?.emberName?.name ?? "OpenSecond";
  const [name, setName] = useState(demo ? "OpenSecond" : serverName);
  const [greeting, setGreeting] = useState<string>(GREETINGS[0]);
  const [onDutyBusy, setOnDutyBusy] = useState(false);

  useEffect(() => {
    if (!demo) setName(serverName);
  }, [demo, serverName]);

  const persistTheme = (patch: ThemeChange) => {
    store
      .getState()
      .syncThemeToServer(patch)
      .then((page) => page && onSyncServerTheme(page))
      .catch(() => undefined);
  };

  const saveName = () => {
    const trimmed = name.trim();
    if (trimmed === serverName) return;
    const client = store.getState().getClient();
    if (!client || preview) {
      pushToast({ title: trimmed ? `Renamed the assistant to ${trimmed}` : "Reset the assistant's name", tone: "success" });
      return;
    }
    client
      .renameEmber(trimmed || null)
      .then(async (reply) => {
        setName(reply.name);
        await store.getState().refreshRoomState();
        pushToast({ title: `Updated name to ${reply.name}`, tone: "success" });
      })
      .catch((err: unknown) => pushToast({ title: err instanceof Error ? err.message : "Could not rename the assistant", tone: "danger" }));
  };

  const setOnDuty = (on: boolean) => {
    const client = store.getState().getClient();
    if (!client || preview) {
      pushToast({ title: on ? "Back on duty (preview)" : "Paused (preview)", tone: "info" });
      return;
    }
    setOnDutyBusy(true);
    client
      .applySettings({ on })
      .then(() => store.getState().refreshRoomState())
      .catch((err: unknown) => pushToast({ title: err instanceof Error ? err.message : "Failed to update status", tone: "danger" }))
      .finally(() => setOnDutyBusy(false));
  };

  const pickAppearance = (appearance: (typeof THEME_OPTIONS)[number]["appearance"]) => {
    setAppearance(appearance);
    persistTheme({ appearance });
  };

  return (
    <div data-testid="w6-assistant-look">
      <W6Section title="Your assistant" detail="What it's called, when it works, and how chat behaves.">
        <div className="wk-card wk-rows">
          <WarmSettingRow
            title="Name"
            detail="Shown in notifications and when it introduces itself"
            control={
              <label className="wk-inp w-[220px] !h-9">
                <input
                  aria-label="Assistant name"
                  data-testid="w6-assistant-name"
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                  onBlur={saveName}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") saveName();
                  }}
                />
              </label>
            }
          />
          <WarmSettingRow
            title="On duty"
            detail={`Off pauses check-ins and scheduled jobs without stopping ${demo ? "Studio Mac" : "this computer"}`}
            control={
              <WarmSwitch checked={state?.on ?? true} disabled={onDutyBusy} onChange={setOnDuty} label="On duty" testId="w6-on-duty" />
            }
          />
          <WarmSettingRow
            title="When you send while it's working"
            detail="Queue waits for the current step. Interrupt stops and reads your message now."
            control={
              <WarmSelect
                label="When you send while it's working"
                testId="w6-busy-send"
                value={busySendMode}
                onChange={(mode) => {
                  store
                    .getState()
                    .setBusySendMode(mode)
                    .catch(() => undefined);
                }}
                options={[
                  { value: "queue", label: "Queue my message" },
                  { value: "interrupt", label: "Interrupt now" },
                ]}
              />
            }
          />
          {/* The greeting's time is not a server setting yet: the preview draws it as the frame does. */}
          {demo && (
            <WarmSettingRow
              title="Morning greeting"
              detail="Lead says hello with what's waiting for your yes"
              control={
                <WarmSelect
                  label="Morning greeting"
                  value={greeting}
                  onChange={setGreeting}
                  options={GREETINGS.map((g) => ({ value: g, label: g }))}
                />
              }
            />
          )}
        </div>
      </W6Section>

      <W6Section title="Look" detail="Morning is bright and airy. Evening is a warm charcoal that's easy on the eyes.">
        <div className="w6-ths" data-testid="w6-theme-picker">
          {THEME_OPTIONS.map((o) => (
            <ThemeTile
              key={o.appearance}
              appearance={o.appearance}
              name={o.name}
              active={choice.appearance === o.appearance}
              onSelect={() => pickAppearance(o.appearance)}
            />
          ))}
        </div>
      </W6Section>

      <section className="w6-sec" aria-label="Look options">
        <div className="wk-card wk-rows">
          <WarmSettingRow
            title="Follow the sun"
            detail={
              demo
                ? "Morning from 7:00 AM, Evening from sunset in Seattle"
                : "Morning by day, Evening from sunset, as your computer sets it"
            }
            control={
              <WarmSwitch
                checked={choice.appearance === "system"}
                onChange={(on) => pickAppearance(on ? "system" : scheme)}
                label="Follow the sun"
                testId="w6-follow-sun"
              />
            }
          />
          <WarmSettingRow
            title="Density"
            detail="Compact fits more rows in lists and chat"
            control={
              <WarmSelect<Density>
                label="Density"
                value={density}
                onChange={(val) => {
                  setDensity(val);
                  persistTheme({ density: val });
                }}
                options={[
                  { value: "compact", label: "Compact" },
                  { value: "comfortable", label: "Comfortable" },
                  { value: "spacious", label: "Spacious" },
                ]}
              />
            }
          />
          <WarmSettingRow
            title="Reduce motion"
            detail="Fewer transitions across the app"
            control={<WarmSwitch checked={reducedMotion} onChange={setReducedMotion} label="Reduce motion" testId="w6-reduce-motion" />}
          />
        </div>
      </section>
    </div>
  );
}
