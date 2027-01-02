import type { PickerInstance } from "@/api/types.ts";
import { ROOM_ICON_PALETTE } from "@/design-system/index.ts";
import { ProviderBadge } from "./ProviderBadge.tsx";
import { ProviderGlyph, providerMarkKind, type MarkKind } from "./ProviderGlyph.tsx";
import { badgeColors, instanceKey } from "./providerModel.ts";

export { ProviderGlyph, providerMarkKind, type MarkKind };
type Colors = { backgroundColor: string; color: string };

/** The family an instance's mark shows: its driver's, else what its label or first model names. */
export function markOf(i: Pick<PickerInstance, "driver" | "label" | "models">): MarkKind {
  if (i.driver === "claude") return "claude";
  if (i.driver === "codex") return "openai";
  const named = `${i.label} ${i.models[0]?.id ?? ""}`.toLowerCase();
  if (named.includes("openrouter")) return "openrouter";
  if (named.includes("ollama")) return "ollama";
  if (/gemini|\bagy\b/.test(named)) return "gemini";
  if (named.includes("claude")) return "claude";
  return /\bgpt|\bo\d|openai/.test(named) ? "openai" : "agent";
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
      <ProviderGlyph kind={markOf(instance)} className="mp-glyph" />
      <ProviderBadge instance={instance} size="xs" colors={colors} className="mp-acct" />
    </span>
  );
}
