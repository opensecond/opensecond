import type { ReactNode } from "react";
import { Badge, Icon, Switch, cn } from "@/design-system/index.ts";
import { useIntakePrivacy } from "./useIntakePrivacy.ts";

/** The quiet tag shown under an app that never leaves this computer. */
export function LocalOnlyBadge({ className }: { className?: string }) {
  return (
    <Badge tone="success" icon={<Icon name="shield-check" className="h-3 w-3" />} className={className} data-testid="local-only-badge">
      Local only
    </Badge>
  );
}

export interface LocalOnlyRowProps {
  /** The source key the server matches (`whatsapp`, `imessage`, `gmail:home`). */
  sourceKey: string;
  /** What the person calls it. */
  title: ReactNode;
  /** Shown under the title when it's on. */
  onNote?: ReactNode;
  /** Shown under the title when it's off. */
  offNote?: ReactNode;
  /** A mark at the left (an app logo or a teammate). */
  leading?: ReactNode;
  className?: string;
  testId?: string;
}

/**
 * One app with its "Local only" switch. On: everything it brings in is handled on this computer and never reaches a
 * cloud model or a cloud room. The switch saves straight to the server.
 */
export function LocalOnlyRow({
  sourceKey,
  title,
  onNote = "Stays on your computer. Never touches cloud AI.",
  offNote = "Your teammates can use it with any AI you've connected.",
  leading,
  className,
  testId,
}: LocalOnlyRowProps) {
  const privacy = useIntakePrivacy();
  const on = privacy.isLocalOnly(sourceKey);
  const id = testId ?? `local-only-${sourceKey.replace(/[^a-z0-9]+/gi, "-")}`;
  return (
    <div data-testid={id} className={cn("flex items-center gap-3 py-2.5", className)}>
      {leading}
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-center gap-2">
          <span className="text-list font-medium text-[var(--eh-text)]">{title}</span>
          {on ? <LocalOnlyBadge /> : null}
        </div>
        <p className="text-caption text-[var(--eh-text-muted)]">{on ? onNote : offNote}</p>
      </div>
      <Switch
        checked={on}
        disabled={!privacy.canSave || privacy.saving}
        aria-label={`Keep ${typeof title === "string" ? title : sourceKey} on this computer`}
        onCheckedChange={(next) => {
          privacy.setSourceLocalOnly(sourceKey, next).catch(() => undefined);
        }}
      />
    </div>
  );
}

/** A one-line status under a list of local-only rows: why a switch can't save, or the last error. */
export function LocalOnlyStatus({ className }: { className?: string }) {
  const privacy = useIntakePrivacy();
  const text =
    privacy.error ??
    (privacy.status === "unsupported"
      ? "Update OpenSecond on your server to keep apps local."
      : privacy.status === "offline"
        ? "Can't reach your server right now. Switches come back when it does."
        : null);
  if (!text) return null;
  return (
    <p role="status" data-testid="local-only-status" className={cn("text-caption text-[var(--eh-text-muted)]", className)}>
      {text}
    </p>
  );
}
