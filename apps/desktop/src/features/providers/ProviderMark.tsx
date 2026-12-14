import type { PickerInstance } from "@/api/types.ts";
import { PROVIDER_MARK_COLORS, ROOM_ICON_PALETTE } from "@/design-system/index.ts";
import { ProviderBadge } from "./ProviderBadge.tsx";
import { badgeColors, instanceKey } from "./providerModel.ts";

export type MarkKind = "claude" | "gemini" | "openai" | "agent";
type Colors = { backgroundColor: string; color: string };

/** The family an instance's mark shows: its driver's, else what its label or first model names. */
export function markOf(i: Pick<PickerInstance, "driver" | "label" | "models">): MarkKind {
  if (i.driver === "claude") return "claude";
  if (i.driver === "codex") return "openai";
  const named = `${i.label} ${i.models[0]?.id ?? ""}`.toLowerCase();
  if (/gemini|\bagy\b/.test(named)) return "gemini";
  if (named.includes("claude")) return "claude";
  return /\bgpt|\bo\d/.test(named) ? "openai" : "agent";
}

/** Each instance's account colours: its own accent, else the next palette hue no other instance uses, so two alike accounts never look the same. */
export function accountColors(instances: readonly Pick<PickerInstance, "id" | "device" | "accent">[]): Map<string, Colors> {
  const taken = new Set(instances.map((i) => badgeColors(i.accent)?.backgroundColor));
  // Neighbouring hues alternate, so the next account never looks like the last.
  const free = [0, 4, 2, 6, 1, 5, 3, 7, 9, 8].map((k) => ROOM_ICON_PALETTE[k]!.deep).filter((c) => !taken.has(c));
  const out = new Map<string, Colors>();
  let n = 0;
  for (const i of instances) {
    const c = badgeColors(i.accent) ?? badgeColors(free[n++ % free.length]);
    if (c) out.set(instanceKey(i), c);
  }
  return out;
}

// Claude's spark: twelve rays of uneven length.
const RAYS = [10, 8, 10.5, 7.5, 9.5, 8.5, 10, 7.5, 10.5, 8, 9, 8.5]
  .map((r, k) => {
    const a = ((k * 30 + 8) * Math.PI) / 180;
    const p = (d: number) => `${(12 + d * Math.cos(a)).toFixed(2)} ${(12 + d * Math.sin(a)).toFixed(2)}`;
    return `M${p(2.2)}L${p(r)}`;
  })
  .join("");

function Glyph({ kind }: { kind: MarkKind }) {
  if (kind === "claude") {
    return <path d={RAYS} stroke={PROVIDER_MARK_COLORS.claude} strokeWidth={2.3} strokeLinecap="round" fill="none" />;
  }
  if (kind === "gemini") {
    return (
      <path
        d="M12 2c.6 5.3 4.7 9.4 10 10-5.3.6-9.4 4.7-10 10-.6-5.3-4.7-9.4-10-10 5.3-.6 9.4-4.7 10-10z"
        fill={PROVIDER_MARK_COLORS.gemini}
      />
    );
  }
  if (kind === "openai") {
    return (
      <g fill="none" stroke="currentColor" strokeWidth={1.6}>
        {[0, 60, 120].map((d) => (
          <rect key={d} x="8.5" y="2.5" width="7" height="19" rx="3.5" transform={`rotate(${d} 12 12)`} />
        ))}
      </g>
    );
  }
  return (
    <g fill="none" stroke="currentColor" strokeWidth={1.7} strokeLinecap="round">
      <rect x="4" y="7" width="16" height="12" rx="3.5" />
      <path d="M12 7V4M9.5 12.5v1.5M14.5 12.5v1.5" />
    </g>
  );
}

export interface ProviderMarkProps {
  instance: Pick<PickerInstance, "driver" | "label" | "initials" | "accent" | "models">;
  colors?: Colors | null;
  /** `rail`: the rail's tab; `row`: beside a model's name. */
  size?: "rail" | "row";
}

/** An instance as its provider's mark with its account's initials, in its colours, in the corner. */
export function ProviderMark({ instance, colors, size = "row" }: ProviderMarkProps) {
  return (
    <span className="mp-mark" data-size={size} aria-hidden="true">
      <svg viewBox="0 0 24 24" className="mp-glyph">
        <Glyph kind={markOf(instance)} />
      </svg>
      <ProviderBadge instance={instance} size="xs" colors={colors} className="mp-acct" />
    </span>
  );
}
