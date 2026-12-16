import type { LiveActivityGroup } from "@/api/types.ts";
import { Icon } from "@/design-system/index.ts";

const ICON_BY_KIND: Partial<Record<LiveActivityGroup["kind"], "file-text" | "search" | "terminal" | "globe" | "bot">> = {
  read: "file-text",
  edit: "file-text",
  search: "search",
  run: "terminal",
  web: "globe",
  subagent: "bot",
};

/** A live activity group's quiet glyph (reading, searching, running, browsing, a helper; a wrench for the rest). */
export function LiveGroupIcon({ kind }: { kind: LiveActivityGroup["kind"] }) {
  return <Icon name={ICON_BY_KIND[kind] ?? "wrench"} className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-tertiary)]" aria-hidden="true" />;
}
