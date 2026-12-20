import { useMemo, type ReactNode } from "react";
import { Button, Icon, cn, useTheme } from "@/design-system/index.ts";
import type { ThemePage } from "@/design-system/theme/types.ts";
import { PrivacyWall, type PrivacyWallApp } from "@/features/privacy/PrivacyWall.tsx";
import { connectionSourceKeys } from "@/features/privacy/intakePrivacy.ts";
import { useIntakePrivacy } from "@/features/privacy/useIntakePrivacy.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { THEME_OPTIONS, ThemeTile } from "./ThemeTile.tsx";

/** A W1 Settings section: a 17px title, a muted line under it, then its content. */
export function W1SettingsSection({ id, title, detail, children }: { id?: string; title: string; detail?: string; children: ReactNode }) {
  return (
    <section id={id} data-testid={id ? `settings-section-${id}` : undefined} className="[&+section]:mt-[26px]">
      <h2 className="text-lead leading-[1.3] font-semibold tracking-[-0.02em] text-[var(--eh-text)]">{title}</h2>
      {detail && <p className="mt-0.5 mb-3 text-body text-[var(--eh-text-muted)]">{detail}</p>}
      {children}
    </section>
  );
}

const SOURCE_TITLES: Record<string, string> = { whatsapp: "WhatsApp", imessage: "iMessage", gmail: "Gmail", slack: "Slack" };
const titleOf = (source: string) => SOURCE_TITLES[source] ?? source.charAt(0).toUpperCase() + source.slice(1);

/** The browser preview's wall, as the W1 frames draw it. */
const PREVIEW_LOCAL: readonly PrivacyWallApp[] = [
  { key: "whatsapp", connector: "whatsapp", title: "Personal WhatsApp", detail: "Stays on your computer" },
  { key: "imessage", connector: "imessage", title: "iMessage", detail: "Stays on your computer" },
];
const PREVIEW_LEAVE: readonly PrivacyWallApp[] = [
  { key: "gmail", connector: "gmail", title: "Gmail", detail: "Only the emails a chat needs" },
  { key: "slack", connector: "slack", title: "Slack", detail: "Only the channels you pick" },
];

/** What stays on this computer and what may leave: the server's Local only list and the apps connected beside it. */
function usePrivacyWallApps(): { localOnly: PrivacyWallApp[]; canLeave: PrivacyWallApp[] } {
  const privacy = useIntakePrivacy();
  const preview = useWorkspace((s) => s.connectionMode === "preview");
  const connections = useWorkspace((s) => s.connectionsCache);
  return useMemo(() => {
    if (preview) return { localOnly: [...PREVIEW_LOCAL], canLeave: [...PREVIEW_LEAVE] };
    const localOnly = privacy.config.localOnlySources.map((source) => ({
      key: source,
      connector: source,
      title: titleOf(source),
      detail: "Stays on your computer",
    }));
    const canLeave = connections
      .filter((c) => c.kind !== "ai" && (c.state === "connected" || c.state === "read_only"))
      .filter((c) => !privacy.isLocalOnly(connectionSourceKeys(c.connector, c.account)))
      .slice(0, 3)
      .map((c) => ({ key: c.id, connector: c.connector, title: c.label || titleOf(c.connector), detail: "Only what a chat needs" }));
    return { localOnly, canLeave };
  }, [connections, preview, privacy]);
}

function HomeCard({
  icon,
  title,
  lines,
  on,
  trailing,
  testId,
}: {
  icon: "monitor" | "cloud";
  title: string;
  lines: readonly string[];
  on?: boolean;
  trailing: ReactNode;
  testId: string;
}) {
  return (
    <div
      data-testid={testId}
      data-selected={on || undefined}
      className={cn(
        "flex items-start gap-3.5 rounded-[16px] border px-[18px] py-4",
        on ? "border-[var(--eh-text)] shadow-[inset_0_0_0_1px_var(--eh-text)]" : "border-[var(--eh-border)]",
      )}
    >
      <Icon name={icon} className="mt-0.5 h-[22px] w-[22px] shrink-0 text-[var(--eh-text)]" aria-hidden="true" />
      <div className="min-w-0 flex-1">
        <b className="block text-body-lg leading-[1.4] font-semibold text-[var(--eh-text)]">{title}</b>
        <p className="mt-px text-list leading-[1.45] text-[var(--eh-text-muted)]">
          {lines.map((l) => (
            <span key={l} className="block">
              {l}
            </span>
          ))}
        </p>
      </div>
      <div className="ml-auto shrink-0">{trailing}</div>
    </div>
  );
}

/** Where OpenSecond lives: this computer (online while it is awake), or the always-on Cloud. */
function WhereItLives({ onSetUpCloud }: { onSetUpCloud: () => void }) {
  const mode = useWorkspace((s) => s.connectionMode);
  const online = mode === "live" || mode === "preview";
  return (
    <div className="grid grid-cols-2 gap-3.5" data-testid="settings-where-it-lives">
      <HomeCard
        testId="where-this-computer"
        icon="monitor"
        title={mode === "preview" ? "Studio Mac" : "This computer"}
        lines={["Works while this Mac is awake.", "Your chats and memory stay here."]}
        on
        trailing={
          <span className="inline-flex items-center gap-[7px] text-list text-[var(--eh-text-muted)]">
            <i
              aria-hidden="true"
              className={cn("h-[7px] w-[7px] rounded-full", online ? "bg-[var(--eh-success)]" : "bg-[var(--eh-text-faint)]")}
            />
            {online ? "Online" : "Offline"}
          </span>
        }
      />
      <HomeCard
        testId="where-cloud"
        icon="cloud"
        title="OpenSecond Cloud"
        lines={["Works day and night.", "Local only apps stay on your Mac."]}
        trailing={
          <Button size="sm" variant="secondary" onClick={onSetUpCloud}>
            Set up
          </Button>
        }
      />
    </div>
  );
}

/**
 * W1.7's Look page: Morning, Evening or Follow the sun drawn as the village; the privacy wall with Guard on it; and
 * where OpenSecond lives.
 */
export function LookOverview({ onSyncServerTheme }: { onSyncServerTheme: (page: ThemePage) => void }) {
  const store = useWorkspaceStoreApi();
  const { choice, setAppearance } = useTheme();
  const wall = usePrivacyWallApps();

  return (
    <div data-testid="settings-look-overview">
      <W1SettingsSection title="Look" detail="Bright by day, soft by night.">
        <div className="grid grid-cols-3 gap-3.5" data-testid="theme-picker">
          {THEME_OPTIONS.map((option) => (
            <ThemeTile
              key={option.appearance}
              appearance={option.appearance}
              name={option.name}
              active={choice.appearance === option.appearance}
              onSelect={() => {
                setAppearance(option.appearance);
                store
                  .getState()
                  .syncThemeToServer({ appearance: option.appearance })
                  .then((page) => page && onSyncServerTheme(page))
                  .catch(() => undefined);
              }}
            />
          ))}
        </div>
      </W1SettingsSection>
      <W1SettingsSection title="Privacy wall" detail="Guard keeps personal messages on your computer, whatever else you connect.">
        <PrivacyWall
          localOnly={wall.localOnly}
          canLeave={wall.canLeave}
          onChooseApps={() => store.getState().navigate({ kind: "connections" })}
        />
      </W1SettingsSection>
      <W1SettingsSection title="Where OpenSecond lives" detail="One home at a time. You can move it later and keep everything.">
        <WhereItLives onSetUpCloud={() => store.getState().navigate({ kind: "settings", pane: "devices" })} />
      </W1SettingsSection>
    </div>
  );
}
