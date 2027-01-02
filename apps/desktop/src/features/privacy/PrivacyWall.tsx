import { CastTile, Icon, LogoTile, TEAMMATE_CAST } from "@/design-system/index.ts";
import { markForConnector } from "@/features/connections/connectorMarks.ts";
import { useAgentsRuntime } from "@/plugins/agents/agentsRouteIds.ts";

export interface PrivacyWallApp {
  key: string;
  connector: string;
  title: string;
  detail: string;
}

/** The bricks of the wall: rows of 20px, half-bricks at the ends of every other row. */
const BRICKS: readonly [number, number][] = [
  [8, 36],
  [47, 37],
];
const HALF_ROW: readonly [number, number][] = [
  [8, 14],
  [25, 40],
  [68, 16],
];

function BrickWall() {
  const rows = Array.from({ length: 9 }, (_, i) => 46 + i * 20);
  return (
    <svg viewBox="0 0 92 208" width={92} height={208} aria-hidden="true" className="block" style={{ color: TEAMMATE_CAST.guard.deep }}>
      <g fill="currentColor" opacity={0.26}>
        {rows.map((y, i) =>
          (i % 2 === 0 ? BRICKS : HALF_ROW).map(([x, w]) => <rect key={`${x}-${y}`} x={x} y={y} width={w} height={17} rx={4} />),
        )}
      </g>
    </svg>
  );
}

function WallApp({ app }: { app: PrivacyWallApp }) {
  const mark = markForConnector(app.connector);
  return (
    <div data-testid={`privacy-wall-app-${app.key}`} className="flex h-[50px] items-center gap-3 text-body leading-[1.35]">
      <LogoTile
        src={mark.logo}
        mono={mark.mono}
        size="sm"
        className="rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)]"
      >
        <Icon name={mark.icon ?? "plug"} className="h-4 w-4" />
      </LogoTile>
      <div className="min-w-0">
        <b className="block truncate font-medium text-[var(--eh-text)]">{app.title}</b>
        <p className="truncate text-caption text-[var(--eh-text-faint)]">{app.detail}</p>
      </div>
    </div>
  );
}

/**
 * The privacy wall: what never leaves this computer on one side, what may leave when you allow it on the other, and
 * Guard on top of the wall between them.
 */
export function PrivacyWall({
  localOnly,
  canLeave,
  onChooseApps,
}: {
  localOnly: readonly PrivacyWallApp[];
  canLeave: readonly PrivacyWallApp[];
  onChooseApps?: () => void;
}) {
  const agentsRuntime = useAgentsRuntime();
  return (
    <div
      data-testid="privacy-wall"
      className="relative mt-[30px] grid min-h-[210px] grid-cols-[1fr_92px_1fr] rounded-[18px] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)]"
    >
      <div
        className="rounded-l-[17px] px-[22px] py-[18px]"
        style={{ background: `color-mix(in srgb, ${TEAMMATE_CAST.guard.disc} 9%, var(--eh-card-bg))` }}
      >
        <h3 className="mb-2.5 text-body font-semibold text-[var(--eh-text)]">Local only</h3>
        {localOnly.length === 0 ? (
          <p className="text-list text-[var(--eh-text-faint)]">Nothing is kept local yet.</p>
        ) : (
          localOnly.map((app) => <WallApp key={app.key} app={app} />)
        )}
        <p className="mt-2 flex items-center gap-2 text-list text-[var(--eh-text-muted)]">
          <Icon name="lock" className="h-4 w-4" aria-hidden="true" />
          Never copied to the cloud
        </p>
      </div>
      <div className="relative overflow-hidden rounded-none">
        <BrickWall />
      </div>
      <div className="pointer-events-none absolute top-[-22px] left-1/2 -translate-x-1/2">
        {agentsRuntime ? (
          <agentsRuntime.TeammateAvatar role="guard" size={108} name="Guard" decorative />
        ) : (
          <CastTile role="guard" size={56} radius={28} name="Guard" decorative />
        )}
      </div>
      <div className="px-[22px] py-[18px]">
        <h3 className="mb-2.5 text-body font-semibold text-[var(--eh-text)]">Can leave, if you allow it</h3>
        {canLeave.length === 0 ? (
          <p className="text-list text-[var(--eh-text-faint)]">No other apps are connected.</p>
        ) : (
          canLeave.map((app) => <WallApp key={app.key} app={app} />)
        )}
        {onChooseApps && (
          <button
            type="button"
            onClick={onChooseApps}
            className="mt-2 text-list font-medium text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-text)]"
          >
            Choose app by app →
          </button>
        )}
      </div>
    </div>
  );
}
