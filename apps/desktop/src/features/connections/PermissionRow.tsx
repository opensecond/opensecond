import { Select, cn } from "@/design-system/index.ts";
import type { ToolPermission } from "./serverStubs.ts";

export const PERMISSIONS = [
  { value: "allow", label: "Allow" },
  { value: "ask", label: "Ask me" },
  { value: "never", label: "Never" },
] as const;

const FIXED_CORE_PERMISSIONS = [
  { value: "ask", label: "Ask me" },
  { value: "never", label: "Never" },
] as const;

export const permissionLabel = (p: ToolPermission) => PERMISSIONS.find((o) => o.value === p)!.label;

/** Canvas Setting Row with a Select: one thing the assistant may do in an app, and whether it may. */
export function PermissionRow({
  title,
  detail,
  value,
  onChange,
  first,
  fixedCore,
  disabled,
  testId,
}: {
  title: string;
  detail?: string;
  value: ToolPermission;
  onChange: (value: ToolPermission) => void;
  first?: boolean;
  /** Fixed-core effects (payments, sending as the owner) never offer "Allow". */
  fixedCore?: boolean;
  disabled?: boolean;
  testId?: string;
}) {
  const options = fixedCore ? FIXED_CORE_PERMISSIONS : PERMISSIONS;
  const safeValue: ToolPermission = fixedCore && value === "allow" ? "ask" : value;

  return (
    <div data-testid={testId} className={cn("flex items-center gap-4 py-3", !first && "border-t border-[var(--eh-border-subtle)]")}>
      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="text-list font-medium text-[var(--eh-text)]">{title}</span>
        {detail && <span className="truncate text-caption text-[var(--eh-text-faint)]">{detail}</span>}
        {fixedCore && <span className="text-micro text-[var(--eh-text-faint)]">Protected action · never runs silently</span>}
      </span>
      <div className="w-[120px] shrink-0">
        <Select options={options} value={safeValue} onChange={onChange} disabled={disabled} />
      </div>
    </div>
  );
}
