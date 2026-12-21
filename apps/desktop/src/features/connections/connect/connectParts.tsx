import type { ReactNode } from "react";
import type { SpaceView } from "@/api/types.ts";
import { Icon, cn } from "@/design-system/index.ts";
import { WarmPageHeader } from "@/features/shell/WarmPageHeader.tsx";
import { useWorkspaceSpaces } from "@/features/shell/spaces.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import "./connect.css";

/** The connect flows' header: "Apps › Connect AI". Apps goes back to the directory. */
export function ConnectHeader({ title }: { title: string }) {
  const store = useWorkspaceStoreApi();
  return (
    <WarmPageHeader
      crumbs={[
        { label: "Apps", testId: "connect-crumb-apps", onClick: () => store.getState().navigate({ kind: "connections" }) },
        { label: title, testId: "connect-crumb-here" },
      ]}
    />
  );
}

/** A brand mark on its raised tile; `mono` paints a one-colour mark in the ink so it follows Morning and Evening. */
export function BrandTile({
  logo,
  mono,
  size = 42,
  glyph,
  radius,
}: {
  logo: string;
  mono?: boolean;
  size?: number;
  glyph?: number;
  radius?: number;
}) {
  const g = glyph ?? Math.round(size * 0.52);
  return (
    <span aria-hidden="true" className="cn-tl" style={{ width: size, height: size, borderRadius: radius ?? Math.round(size * 0.28) }}>
      {mono ? (
        <span style={{ width: g, height: g, mask: `url("${logo}") center / contain no-repeat` }} />
      ) : (
        <img src={logo} alt="" width={g} height={g} />
      )}
    </span>
  );
}

/** The step bars and their caption ("Step 1 of 3 · Choose"). */
export function StepBars({ step, of, caption, width = 220 }: { step: number; of: number; caption: string; width?: number }) {
  return (
    <div style={{ width }} className="flex-none" data-testid="connect-steps">
      <div className="cn-steps" aria-hidden="true">
        {Array.from({ length: of }, (_, i) => (
          <i key={i} className={cn(i < step && "on")} />
        ))}
      </div>
      <p className="wk-xs wk-mt mt-1.5">
        Step {step} of {of} · {caption}
      </p>
    </div>
  );
}

export interface SpaceChoice {
  id: number;
  label: string;
}

/** The Spaces you can pick for an account: yours, never the agents' own. */
export function useSpaceChoices(): SpaceChoice[] {
  const { allSpaces } = useWorkspaceSpaces();
  return spaceChoicesOf(allSpaces);
}

export function spaceChoicesOf(spaces: readonly SpaceView[]): SpaceChoice[] {
  const own = spaces.filter((s) => s.kind !== "agent");
  return own.length > 0 ? own.map((s) => ({ id: s.id, label: s.name })) : [{ id: 1, label: "Personal" }];
}

/** "Which space is it for?": one chip per Space, a radio group. */
export function SpaceChips({
  label,
  choices,
  value,
  onChange,
  onNewSpace,
  testId = "connect-space",
}: {
  label: string;
  choices: readonly SpaceChoice[];
  value: number;
  onChange: (id: number) => void;
  onNewSpace?: () => void;
  testId?: string;
}) {
  return (
    <div role="radiogroup" aria-label={label} className="flex flex-wrap gap-[7px]">
      {choices.map((c) => (
        <button
          key={c.id}
          type="button"
          role="radio"
          aria-checked={value === c.id}
          data-testid={`${testId}-${c.id}`}
          className="wk-chip"
          onClick={() => onChange(c.id)}
        >
          {c.label}
        </button>
      ))}
      {onNewSpace && (
        <button type="button" data-testid={`${testId}-new`} className="wk-chip dash" onClick={onNewSpace}>
          <Icon name="plus" aria-hidden="true" className="h-3.5 w-3.5" />
          New space
        </button>
      )}
    </div>
  );
}

/** A quiet line with an icon ("Your sign-in goes straight to the provider."). */
export function ConnectNote({
  icon = "lock",
  children,
  className,
}: {
  icon?: "lock" | "shield" | "info";
  children: ReactNode;
  className?: string;
}) {
  return (
    <p className={cn("cn-note", className)}>
      <Icon name={icon} aria-hidden="true" className="h-3.5 w-3.5" />
      <span>{children}</span>
    </p>
  );
}
