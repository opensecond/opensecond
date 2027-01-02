import { useEffect, useState } from "react";
import { CastTile, Icon, IconButton, cn } from "@/design-system/index.ts";
import { useAgentsRuntime } from "@/plugins/agents/agentsRouteIds.ts";
import { Accent } from "./onboardingParts.tsx";
import { VillageScene, useSceneMode } from "./WarmScene.tsx";

/** True once the person clicks into the message box: the greeting folds away for quiet daily focus. */
function useComposerFocused(): boolean {
  const [focused, setFocused] = useState(false);
  useEffect(() => {
    const onFocus = (event: FocusEvent) => {
      const target = event.target;
      if (target instanceof Element && target.closest('[data-testid="composer-input"]')) setFocused(true);
    };
    document.addEventListener("focusin", onFocus);
    return () => document.removeEventListener("focusin", onFocus);
  }, []);
  return focused;
}

/**
 * The first hello after setup: a sunlit (or twilight) strip with the Lead waving, saying the teammates are settled
 * in. It folds away when the message box is clicked, or with its close button.
 */
export function SettledInBanner({ name }: { name?: string | null }) {
  const mode = useSceneMode();
  const agentsRuntime = useAgentsRuntime();
  const focused = useComposerFocused();
  const [closed, setClosed] = useState(false);
  const folded = closed || focused;
  const hello = mode === "evening" ? "Good evening" : "Good morning";
  return (
    <div
      data-testid="first-chat-settled"
      data-folded={folded || undefined}
      aria-hidden={folded || undefined}
      className={cn(
        "grid transition-[grid-template-rows,opacity] duration-300 ease-out",
        folded ? "grid-rows-[0fr] opacity-0" : "grid-rows-[1fr] opacity-100",
      )}
    >
      <div className="min-h-0 overflow-hidden">
        <section className="relative isolate flex min-h-[148px] items-center gap-5 overflow-hidden rounded-[28px] bg-[var(--eh-sun-soft)] py-6 pr-6 pl-5">
          <div
            aria-hidden="true"
            className="absolute inset-y-0 right-0 -z-10 w-[58%] [mask-image:linear-gradient(to_right,transparent,black_38%)]"
          >
            <VillageScene mode={mode} />
          </div>
          {agentsRuntime ? (
            <agentsRuntime.TeammateAvatar role="lead" state="happy" size={104} decorative className="shrink-0" />
          ) : (
            <CastTile role="lead" size={64} radius={32} decorative className="shrink-0" />
          )}
          <div className="min-w-0 flex-1">
            <h2 className="text-screen-title leading-[1.15] font-semibold tracking-[-0.025em] text-[var(--eh-text)]">
              {hello}
              {name ? `, ${name}` : ""} — your teammates are <Accent>settled in</Accent>
            </h2>
            <p className="mt-1.5 text-body text-[var(--eh-text-muted)]">They’ll come to you when something needs you.</p>
          </div>
          <IconButton
            aria-label="Close the greeting"
            data-testid="first-chat-settled-close"
            size="sm"
            variant="ghost"
            tabIndex={folded ? -1 : undefined}
            className="absolute top-3 right-3 rounded-full bg-[var(--eh-card-bg)]"
            icon={<Icon name="x" className="h-3.5 w-3.5" />}
            onClick={() => setClosed(true)}
          />
        </section>
      </div>
    </div>
  );
}
