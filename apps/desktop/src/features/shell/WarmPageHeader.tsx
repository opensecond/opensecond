import { Fragment, type ReactNode } from "react";
import { Icon, type IconName } from "@/design-system/index.ts";
import { SunMoonToggle } from "./SunMoonToggle.tsx";

export interface WarmCrumb {
  label: string;
  /** Opens that level; the last crumb is where you are and has none. */
  onClick?: () => void;
  testId?: string;
}

/**
 * A page's own 60px header (W3–W8): its icon and name ("Work", "Tasks", "Calendar") or a trail ("Settings › Models"),
 * then its tabs, then its actions and the Morning / Evening switch. The bar is the window's drag region; everything you
 * can press in it is not.
 */
export function WarmPageHeader({
  icon,
  title,
  subtitle,
  crumbs,
  tabs,
  actions,
  testId = "warm-page-header",
}: {
  icon?: IconName;
  title?: ReactNode;
  /** A faint line after the title ("· Toronto flight · thread"). */
  subtitle?: ReactNode;
  crumbs?: readonly WarmCrumb[];
  tabs?: ReactNode;
  actions?: ReactNode;
  testId?: string;
}) {
  return (
    <header data-testid={testId} className="wk-hd eh-drag-region select-none">
      <div className="wk-hd-ti eh-no-drag">
        {crumbs ? (
          <nav aria-label="Breadcrumb" className="flex min-w-0 items-center gap-2">
            {crumbs.map((c, i) => {
              const last = i === crumbs.length - 1;
              return (
                <Fragment key={`${c.label}-${i}`}>
                  {i > 0 && (
                    <span aria-hidden="true" className="wk-crumb-sep">
                      <Icon name="chevron-right" className="h-3.5 w-3.5" />
                    </span>
                  )}
                  {last ? (
                    <b aria-current="page" data-testid={c.testId} className="truncate text-header tracking-[-0.015em]">
                      {c.label}
                    </b>
                  ) : (
                    <button type="button" data-testid={c.testId} className="wk-crumb" onClick={c.onClick}>
                      {c.label}
                    </button>
                  )}
                </Fragment>
              );
            })}
          </nav>
        ) : (
          <>
            {icon && (
              <span className="wk-hd-ic" aria-hidden="true">
                <Icon name={icon} className="h-[17px] w-[17px]" />
              </span>
            )}
            {title && <b>{title}</b>}
            {subtitle && <span className="truncate">{subtitle}</span>}
          </>
        )}
      </div>
      {tabs && <div className="eh-no-drag ml-4 flex">{tabs}</div>}
      <span className="wk-fl" />
      <div className="wk-hd-act eh-no-drag">
        {actions}
        <SunMoonToggle />
      </div>
    </header>
  );
}
