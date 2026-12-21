import type { ReactNode } from "react";
import { Icon, type IconName } from "@/design-system/index.ts";
import chromeLogo from "@/design-system/logos/chrome.svg";
import claudeLogo from "@/design-system/logos/claude.svg";
import geminiLogo from "@/design-system/logos/gemini.svg";
import ollamaLogo from "@/design-system/logos/ollama.svg";
import openaiLogo from "@/design-system/logos/openai.svg";
import { WarmTag } from "@/design-system/warm/Warm.tsx";
import "./w6.css";

/** A W6 section: its 17px title, a muted line, then what it holds. */
export function W6Section({
  title,
  detail,
  action,
  children,
  testId,
  id,
}: {
  title: string;
  detail?: string;
  action?: ReactNode;
  children: ReactNode;
  testId?: string;
  id?: string;
}) {
  return (
    <section className="w6-sec" data-testid={testId} id={id} aria-label={title}>
      <div className="flex items-start gap-2.5">
        <div className="min-w-0 flex-1">
          <h2 className="wk-h2">{title}</h2>
          {detail && <p className="wk-h2-sub">{detail}</p>}
        </div>
        {action}
      </div>
      {children}
    </section>
  );
}

/** Everything else a section can do, folded under the frame. */
export function W6More({ label, children, testId, open }: { label: string; children: ReactNode; testId?: string; open?: boolean }) {
  return (
    <details className="w6-more" data-testid={testId} open={open || undefined}>
      <summary>
        <Icon name="chevron-right" aria-hidden="true" className="h-3.5 w-3.5 transition-transform" />
        {label}
      </summary>
      {children}
    </details>
  );
}

const LOGOS = { claude: claudeLogo, openai: openaiLogo, ollama: ollamaLogo, gemini: geminiLogo, chrome: chromeLogo } as const;
/** One-colour marks follow the ink so they read by night too. */
const MONO = new Set(["openai", "ollama"]);

/** A brand mark or an icon on the raised tile. */
export function W6Tile({ logo, icon, size = 34, radius }: { logo?: keyof typeof LOGOS; icon?: IconName; size?: number; radius?: number }) {
  const src = logo ? LOGOS[logo] : null;
  return (
    <span aria-hidden="true" className="w6-tl" style={{ width: size, height: size, borderRadius: radius ?? Math.round(size * 0.3) }}>
      {src ? (
        MONO.has(logo!) ? (
          <span className="w6-mono" style={{ mask: `url("${src}") center / contain no-repeat` }} />
        ) : (
          <img src={src} alt="" />
        )
      ) : icon ? (
        <Icon name={icon} className="h-[19px] w-[19px]" />
      ) : null}
    </span>
  );
}

/** Running, Online, Offline, Paired, Needs update. */
export function W6Status({ tone, children, testId }: { tone: "ok" | "sun" | "quiet"; children: ReactNode; testId?: string }) {
  return (
    <WarmTag tone={tone === "quiet" ? "neutral" : tone} dot strong testId={testId}>
      {children}
    </WarmTag>
  );
}
