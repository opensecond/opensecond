import { useMemo, useState } from "react";
import { Icon } from "@/design-system/index.ts";
import { SunMoonToggle } from "@/features/shell/SunMoonToggle.tsx";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { AppsW1Board, W1Segmented, type W1SpaceCardModel } from "./AppsW1Board.tsx";
import { W1_DEMO_GMAIL_ACCOUNTS, W1_DEMO_SPACES, w1DemoAppsCount } from "./w1AppsDemo.ts";

export type AppsW1Tab = "yours" | "browse";
export type AppsW1View = "space" | "app";

/** The W1 Apps header: the page's name and what it is for, with the Morning / Evening switch. */
export function AppsW1Header() {
  return (
    <header className="eh-drag-region flex h-[60px] shrink-0 items-center gap-3.5 border-b border-[var(--eh-border-subtle)] pr-5 pl-7">
      <div className="flex min-w-0 items-center gap-2 text-body-lg">
        <b className="text-section-title font-semibold tracking-[-0.015em] text-[var(--eh-text)]">Apps</b>
        <span className="text-body text-[var(--eh-text-faint)]">·</span>
        <span className="truncate text-body text-[var(--eh-text-faint)]">What your teammates can reach</span>
      </div>
      <span className="flex-1" />
      <SunMoonToggle className="eh-no-drag" />
    </header>
  );
}

/**
 * W1.6 in the browser preview (`?demo=1`): Alex's apps by Space (Personal, Calico, Northstar), Gmail used from two
 * accounts and kept apart, and memory sharing off with Guard on watch. Browse, By app and Add open the full Apps page.
 */
export function AppsW1Page({ onOpenClassic }: { onOpenClassic: (tab: AppsW1Tab, view: AppsW1View) => void }) {
  const store = useWorkspaceStoreApi();
  const [query, setQuery] = useState("");
  const [keptApart, setKeptApart] = useState(true);
  const [shared, setShared] = useState(false);

  // One app counts once, however many accounts it is connected from.
  const total = w1DemoAppsCount();
  const spaces = useMemo<W1SpaceCardModel[]>(() => {
    const q = query.trim().toLowerCase();
    return W1_DEMO_SPACES.map((s) => ({
      ...s,
      apps: q ? s.apps.filter((a) => `${a.title} ${a.detail}`.toLowerCase().includes(q)) : s.apps,
      onAddApp: () => onOpenClassic("browse", "space"),
      onOpen: () => store.getState().navigate({ kind: "space", spaceId: s.id }),
    })).filter((s) => !q || s.apps.length > 0);
  }, [onOpenClassic, query, store]);

  return (
    <div data-testid="connections-page" data-look="w1" className="flex h-full min-h-0 flex-col bg-[var(--eh-bg)] text-[var(--eh-text)]">
      <AppsW1Header />
      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="flex items-center gap-3 px-8 pt-5">
          <W1Segmented<AppsW1Tab>
            label="Apps"
            testId="connections-tab"
            value="yours"
            options={[
              { id: "yours", label: `Yours ${total}` },
              { id: "browse", label: "Browse" },
            ]}
            onChange={(tab) => tab === "browse" && onOpenClassic("browse", "space")}
          />
          <label className="flex h-[38px] min-w-0 flex-1 items-center gap-2.5 rounded-full border border-[var(--eh-border)] px-[15px] text-body text-[var(--eh-text-faint)] focus-within:border-[var(--eh-border-heavy)]">
            <Icon name="search" className="h-[15px] w-[15px] shrink-0" aria-hidden="true" />
            <input
              data-testid="connections-search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Search apps"
              aria-label="Search apps"
              className="min-w-0 flex-1 bg-transparent text-[var(--eh-text)] outline-none placeholder:text-[var(--eh-text-faint)]"
            />
          </label>
          <W1Segmented<AppsW1View>
            label="Group apps"
            testId="apps-view"
            value="space"
            options={[
              { id: "space", label: "By space" },
              { id: "app", label: "By app" },
            ]}
            onChange={(view) => view === "app" && onOpenClassic("yours", "app")}
          />
        </div>
        <AppsW1Board
          spaces={spaces}
          multiAccount={{
            connector: "gmail",
            title: "Gmail",
            accounts: W1_DEMO_GMAIL_ACCOUNTS,
            keptApart,
            keptApartDetail: "Northstar mail never shows up in Personal chats, and the other way around.",
            onKeptApartChange: setKeptApart,
            onAddAccount: () => onOpenClassic("yours", "app"),
            onOpen: () => store.getState().navigate({ kind: "appAccounts" }),
          }}
          memoryShare={{
            shared,
            onSharedChange: setShared,
            onSeeMemory: () => store.getState().navigate({ kind: "settings", pane: "aboutYou" }),
          }}
        />
      </div>
    </div>
  );
}
