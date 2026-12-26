// License: PolyForm-Noncommercial-1.0.0

import type { Pr5GlyphKind } from "@opensecond/client-sync/workItemPresentation";
import { cn } from "@/design-system/index.ts";

/**
 * 16px/22px/28px PR 5 work-item status glyph matching Doop `C37X2i8KBN` / `pufMUVMvao`:
 * - `ok`: filled green circle + checkmark (proven)
 * - `bad`: filled red circle + X cross (failed CI)
 * - `hand`: filled grey circle + checkmark (closed by hand or before proof was saved)
 * - `go`: green ring + dot (agent working)
 * - `need`: solid amber dot (needs you)
 * - `ask`: ink circle + dot (lead must decide)
 * - `x`: grey crossed circle (cancelled)
 * - `q`: grey circle + question mark (unknown / no lead yet)
 * - `hollow`: dashed muted circle (not started or proof missing)
 */
export function WorkItemGlyph({ state, size = 16, className }: { state: Pr5GlyphKind; size?: number; className?: string }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      data-glyph={state}
      aria-hidden="true"
      className={cn("shrink-0", className)}
    >
      {state === "ok" ? (
        <>
          <circle cx="8" cy="8" r="7.5" fill="var(--iss-ok)" />
          <path d="M4.8 8.3l2.2 2.2 4.3-4.7" stroke="var(--eh-bg)" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
        </>
      ) : state === "bad" ? (
        <>
          <circle cx="8" cy="8" r="7.5" fill="var(--iss-bad)" />
          <path d="M5.4 5.4l5.2 5.2M10.6 5.4l-5.2 5.2" stroke="var(--eh-bg)" strokeWidth="1.8" strokeLinecap="round" />
        </>
      ) : state === "go" ? (
        <>
          <circle cx="8" cy="8" r="6.7" stroke="var(--iss-ok)" strokeWidth="1.6" opacity="0.45" />
          <circle cx="8" cy="8" r="3.4" fill="var(--iss-ok)" />
        </>
      ) : state === "hand" ? (
        <>
          <circle cx="8" cy="8" r="7.5" fill="var(--iss-faint)" />
          <path d="M4.8 8.3l2.2 2.2 4.3-4.7" stroke="var(--eh-bg)" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
        </>
      ) : state === "x" ? (
        <>
          <circle cx="8" cy="8" r="6.7" stroke="var(--iss-faint)" strokeWidth="1.6" />
          <path d="M3.5 12.5l9-9" stroke="var(--iss-faint)" strokeWidth="1.6" />
        </>
      ) : state === "ask" ? (
        <>
          <circle cx="8" cy="8" r="6.7" stroke="var(--eh-text)" strokeWidth="1.6" />
          <circle cx="8" cy="8" r="1.8" fill="var(--eh-text)" />
        </>
      ) : state === "q" ? (
        <>
          <circle cx="8" cy="8" r="6.7" stroke="var(--iss-faint)" strokeWidth="1.6" />
          <path
            d="M6.2 6.4a1.8 1.8 0 1 1 2.7 1.6c-.6.35-.9.6-.9 1.2M8 11.3v.01"
            stroke="var(--iss-faint)"
            strokeWidth="1.5"
            strokeLinecap="round"
          />
        </>
      ) : state === "need" ? (
        <circle cx="8" cy="8" r="5" fill="var(--eh-ring-needs)" />
      ) : (
        <circle cx="8" cy="8" r="6.7" stroke="var(--iss-off)" strokeWidth="1.6" strokeDasharray="2.6 2.6" />
      )}
    </svg>
  );
}
