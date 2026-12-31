import { PROVIDER_MARK_COLORS } from "@/design-system/index.ts";

export type MarkKind = "claude" | "gemini" | "openai" | "openrouter" | "ollama" | "agent";

/** Maps a provider driver/family slug (`"claude"`, `"openai"`, `"codex"`, `"gemini"`, `"openrouter"`, `"ollama"`) to its mark kind. */
export function providerMarkKind(slug: string | null | undefined): MarkKind {
  const s = slug?.toLowerCase() ?? "";
  if (s === "claude") return "claude";
  if (s === "codex" || s === "openai") return "openai";
  if (s === "gemini" || s === "openrouter" || s === "ollama") return s;
  return "agent";
}

// Claude's spark: twelve rays of uneven length.
const RAYS = [10, 8, 10.5, 7.5, 9.5, 8.5, 10, 7.5, 10.5, 8, 9, 8.5]
  .map((r, k) => {
    const a = ((k * 30 + 8) * Math.PI) / 180;
    const p = (d: number) => `${(12 + d * Math.cos(a)).toFixed(2)} ${(12 + d * Math.sin(a)).toFixed(2)}`;
    return `M${p(2.2)}L${p(r)}`;
  })
  .join("");

const STROKE_PATH: Record<"openrouter" | "ollama" | "agent", string> = {
  openrouter: "M4 12h6l6-5h4M10 12l6 5h4m2-12 2 2-2 2m-2 6 2 2-2 2",
  ollama: "M8.5 7.5V4.5l2 1.8h3l2-1.8v3c1.6.9 2.5 2.7 2.5 4.8V19h-12v-6.7c0-2.1.9-3.9 2.5-4.8ZM9.8 11.8v.8M14.2 11.8v.8M10.5 15.2h3",
  agent:
    "M7.5 7h9A3.5 3.5 0 0 1 20 10.5v5A3.5 3.5 0 0 1 16.5 19h-9A3.5 3.5 0 0 1 4 15.5v-5A3.5 3.5 0 0 1 7.5 7ZM12 7V4M9.5 12.5v1.5M14.5 12.5v1.5",
};

/** Provider logo glyph without an account initials badge, shared by `ProviderMark` and compact list circles. */
export function ProviderGlyph({ kind, className }: { kind: MarkKind; className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} aria-hidden="true" fill="none">
      {kind === "claude" ? (
        <path d={RAYS} stroke={PROVIDER_MARK_COLORS.claude} strokeWidth={2.3} strokeLinecap="round" />
      ) : kind === "gemini" ? (
        <path
          d="M12 2c.6 5.3 4.7 9.4 10 10-5.3.6-9.4 4.7-10 10-.6-5.3-4.7-9.4-10-10 5.3-.6 9.4-4.7 10-10z"
          fill={PROVIDER_MARK_COLORS.gemini}
        />
      ) : kind === "openai" ? (
        <g stroke="currentColor" strokeWidth={1.6}>
          {[0, 60, 120].map((d) => (
            <rect key={d} x="8.5" y="2.5" width="7" height="19" rx="3.5" transform={`rotate(${d} 12 12)`} />
          ))}
        </g>
      ) : (
        <path d={STROKE_PATH[kind]} stroke="currentColor" strokeWidth={1.75} strokeLinecap="round" strokeLinejoin="round" />
      )}
    </svg>
  );
}
