import { Icon } from "./Icon.tsx";
import { useEffect, useState } from "react";
import { cn } from "../utils/cn.ts";

export interface CodeBlockProps {
  code: string;
  language?: string;
  className?: string;
}

/** Monospace code block with language badge, native text selection, and one-click copy. */
export function CodeBlock({ code, language, className }: CodeBlockProps) {
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!copied) return undefined;
    const timer = setTimeout(() => setCopied(false), 1800);
    return () => clearTimeout(timer);
  }, [copied]);

  const handleCopy = () => {
    const clipboard = typeof navigator !== "undefined" ? navigator.clipboard : undefined;
    if (!clipboard?.writeText) {
      setCopied(true);
      return;
    }
    void clipboard.writeText(code).then(
      () => setCopied(true),
      () => undefined,
    );
  };

  return (
    <div className={cn("my-2.5 overflow-hidden rounded-[12px] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)]", className)}>
      <div className="flex h-8 items-center justify-between border-b border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3">
        <span className="font-mono text-micro font-medium lowercase tracking-[0.02em] text-[var(--eh-text-faint)]">
          {language?.trim() || "text"}
        </span>
        <button
          type="button"
          onClick={handleCopy}
          aria-label={copied ? "Copied code" : "Copy code"}
          className="inline-flex items-center gap-1 rounded-[var(--eh-radius-sm)] px-2 py-0.5 text-micro font-medium text-[var(--eh-text-muted)] transition-colors duration-150 hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
        >
          {copied ? (
            <>
              <Icon name="check" className="h-3 w-3 text-[var(--eh-success)]" aria-hidden="true" />
              <span className="text-[var(--eh-success)]">Copied</span>
            </>
          ) : (
            <>
              <Icon name="copy" className="h-3 w-3" aria-hidden="true" />
              <span>Copy</span>
            </>
          )}
        </button>
      </div>
      <pre className="m-0 overflow-x-auto px-3.5 py-3 font-mono text-caption leading-[1.6] text-[var(--eh-text)] select-text">
        <code>{code}</code>
      </pre>
    </div>
  );
}
