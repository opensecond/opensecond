import type { ReactNode, Ref } from "react";
import { Icon } from "@/design-system/index.ts";
import { WarmButton, WarmDot } from "@/design-system/warm/Warm.tsx";
import { WarmPageHeader } from "@/features/shell/WarmPageHeader.tsx";
import type { EntryState, Mark } from "./directory.ts";
import "./apps7.css";

/** An app's mark on a W7 tile: a brand logo (inked when it is one colour) or an icon. */
export function AppTile({ mark, size = 34 }: { mark: Mark; size?: number }) {
  const glyph = Math.round(size * 0.53);
  return (
    <span className="a7-tl" style={{ width: size, height: size }} aria-hidden="true">
      {mark.logo ? (
        mark.mono ? (
          <span className="a7-mono" style={{ width: glyph, height: glyph, mask: `url("${mark.logo}") center / contain no-repeat` }} />
        ) : (
          <img src={mark.logo} alt="" style={{ width: glyph, height: glyph }} />
        )
      ) : (
        <Icon name={mark.icon ?? "plug"} style={{ width: glyph * 0.9, height: glyph * 0.9 }} />
      )}
    </span>
  );
}

/**
 * The Apps header: "Apps" and what it is for on Yours, the trail "Apps › Browse" on Browse with "Add an MCP server",
 * and the ways on to Accounts and Spaces.
 */
export function AppsHeader({
  tab,
  subtitle,
  onYours,
  onAddMcp,
  onAccounts,
  onSpaces,
}: {
  tab: "yours" | "browse";
  subtitle: string;
  onYours: () => void;
  onAddMcp?: () => void;
  onAccounts?: () => void;
  onSpaces?: () => void;
}) {
  const actions = (
    <>
      {tab === "yours" && onAccounts && (
        <WarmButton size="sm" tone="quiet" data-testid="connections-open-accounts" onClick={onAccounts}>
          Accounts
        </WarmButton>
      )}
      {tab === "yours" && onSpaces && (
        <WarmButton size="sm" tone="quiet" data-testid="connections-open-spaces" onClick={onSpaces}>
          Spaces
        </WarmButton>
      )}
      {onAddMcp && (
        <WarmButton
          size="sm"
          data-testid="connections-add-mcp"
          icon={<Icon name="plug" aria-hidden="true" className="h-3.5 w-3.5" />}
          onClick={onAddMcp}
        >
          Add an MCP server
        </WarmButton>
      )}
    </>
  );
  return tab === "browse" ? (
    <WarmPageHeader
      testId="connections-header"
      crumbs={[{ label: "Apps", onClick: onYours, testId: "connections-crumb-apps" }, { label: "Browse" }]}
      actions={actions}
    />
  ) : (
    <WarmPageHeader
      testId="connections-header"
      icon="layout-grid"
      title={
        <span role="heading" aria-level={1}>
          Apps
        </span>
      }
      subtitle={
        <>
          · <span>{subtitle}</span>
        </>
      }
      actions={actions}
    />
  );
}

/** Yours | Browse, and the search under the page's "/" shortcut. */
export function AppsTopBar({
  tab,
  yours,
  browse,
  onTab,
  query,
  onQuery,
  placeholder,
  searchRef,
}: {
  tab: "yours" | "browse";
  yours: number;
  browse: number;
  onTab: (tab: "yours" | "browse") => void;
  query: string;
  onQuery: (q: string) => void;
  placeholder: string;
  searchRef: Ref<HTMLInputElement>;
}) {
  return (
    <div className="a7-top">
      <div role="tablist" aria-label="Apps" className="a7-seg">
        {(
          [
            ["yours", "Yours", yours],
            ["browse", "Browse", browse],
          ] as const
        ).map(([id, label, n]) => (
          <button
            key={id}
            type="button"
            role="tab"
            aria-selected={tab === id}
            data-testid={`connections-tab-${id}`}
            onClick={() => onTab(id)}
          >
            {label} {n}
          </button>
        ))}
      </div>
      <label className="a7-search">
        <Icon name="search" aria-hidden="true" className="h-[15px] w-[15px] shrink-0" />
        <input
          ref={searchRef}
          data-testid="connections-search"
          aria-label="Search apps"
          value={query}
          onChange={(e) => onQuery(e.target.value)}
          placeholder={placeholder}
        />
        <kbd>/</kbd>
      </label>
    </div>
  );
}

export interface BrowseRailItem {
  id: string;
  label: string;
  n: number;
  testId?: string;
}

/** The Browse column of categories: everything, what is suggested, each category, then what you added yourself. */
export function BrowseRail({
  groups,
  pick,
  onPick,
}: {
  groups: readonly (readonly BrowseRailItem[])[];
  pick: string;
  onPick: (id: string) => void;
}) {
  return (
    <nav aria-label="Categories" className="a7-rail">
      {groups
        .filter((g) => g.length > 0)
        .map((g, gi) => (
          <div key={g[0]!.id}>
            {gi > 0 && <div className="a7-rail-hr" />}
            {g.map((item) => (
              <button
                key={item.id}
                type="button"
                className="a7-rail-i"
                data-testid={item.testId}
                aria-current={pick === item.id ? "page" : undefined}
                onClick={() => onPick(item.id)}
              >
                <span className="truncate">{item.label}</span>
                <span>{item.n}</span>
              </button>
            ))}
          </div>
        ))}
    </nav>
  );
}

/** Small capitals over a list, with a quiet note on the right ("A to Z · 312"). */
export function BrowseSection({ label, note }: { label: string; note?: ReactNode }) {
  return (
    <div className="a7-sec">
      <span className="wk-lbl">{label}</span>
      {note !== undefined && <span>{note}</span>}
    </div>
  );
}

export interface BrowseAiItem {
  id: string;
  name: string;
  detail: string;
  state: "connected" | "local" | "available" | "attention";
  mark: Mark;
  onOpen: () => void;
}

/** An AI assistant you bring your own plan for: Connected, Local, or a Connect button. */
export function BrowseAiCard({ item }: { item: BrowseAiItem }) {
  return (
    <button
      type="button"
      data-testid={`connection-tile-${item.id}`}
      data-state={item.state === "local" ? "connected" : item.state}
      className="wk-card a7-ai"
      onClick={item.onOpen}
    >
      <AppTile mark={item.mark} size={36} />
      <span className="a7-t">
        <b>{item.name}</b>
        <p>{item.detail}</p>
      </span>
      {item.state === "connected" ? (
        <span className="a7-pill ok">
          <WarmDot tone="ok" />
          Connected
        </span>
      ) : item.state === "local" ? (
        <span className="a7-pill">Local</span>
      ) : item.state === "attention" ? (
        <span className="a7-pill wait">Needs you</span>
      ) : (
        <span className="wk-btn sm" aria-hidden="true">
          Connect
        </span>
      )}
    </button>
  );
}

const STATE_LABEL: Record<EntryState, string> = { connected: "Connected", attention: "Needs you", paused: "Paused", available: "" };

export interface BrowseAppItem {
  id: string;
  name: string;
  detail: string;
  state: EntryState;
  readOnly?: boolean;
  mark: Mark;
  onOpen: () => void;
}

/** One app in the A to Z list: its mark, name and a line, then a + or how it is connected. */
export function BrowseAppRow({ item }: { item: BrowseAppItem }) {
  const label = item.readOnly && item.state === "connected" ? "Read only" : STATE_LABEL[item.state];
  return (
    <button type="button" data-testid={`connection-row-${item.id}`} className="a7-row" onClick={item.onOpen}>
      <AppTile mark={item.mark} />
      <span className="a7-t">
        <b>{item.name}</b>
        <p>{item.detail}</p>
      </span>
      {item.state === "available" ? (
        <span className="a7-plus" aria-label={`Connect ${item.name}`}>
          <Icon name="plus" aria-hidden="true" className="h-3.5 w-3.5" />
        </span>
      ) : (
        <span className="a7-state">
          {item.state !== "paused" && <WarmDot tone={item.state === "connected" ? "ok" : "sun"} />}
          {label}
        </span>
      )}
    </button>
  );
}

/** The dashed way out at the end of the list: any app with an MCP server, by its address. */
export function BrowseCantFind({ onAdd }: { onAdd: () => void }) {
  return (
    <button type="button" data-testid="connection-row-add-mcp" className="a7-more" onClick={onAdd}>
      <AppTile mark={{ icon: "plug" }} />
      <p>
        <b>Can&apos;t find it?</b> Add any MCP server by its address.
      </p>
      <span className="wk-lnk ink">Add an MCP server →</span>
    </button>
  );
}

/** The Browse body under the page header: categories, then the AI cards and the A to Z list. */
export function BrowseMain({
  ai,
  listLabel,
  listNote,
  apps,
  onAddMcp,
}: {
  ai?: readonly BrowseAiItem[];
  listLabel: string;
  listNote: string;
  apps: readonly BrowseAppItem[];
  onAddMcp: () => void;
}) {
  return (
    <>
      {ai && ai.length > 0 && (
        <>
          <BrowseSection label="AI assistants & agents" note="Bring your own plan" />
          <div className="a7-grid2">
            {ai.map((item) => (
              <BrowseAiCard key={item.id} item={item} />
            ))}
          </div>
        </>
      )}
      <BrowseSection label={listLabel} note={listNote} />
      <div className="a7-apps">
        {apps.map((item) => (
          <BrowseAppRow key={item.id} item={item} />
        ))}
      </div>
      <BrowseCantFind onAdd={onAddMcp} />
    </>
  );
}
