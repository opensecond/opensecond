import { useState } from "react";
import type { TaskArtifact, XReply, XReplyOption } from "@/api/types.ts";
import { Button, cn, useToast, Icon } from "@/design-system/index.ts";
import { copyToClipboard, fireAndForget } from "@/features/phase3Data.ts";

/** Checks that an external X link is strictly an `http:` or `https:` web URL. */
export function isSafeWebUrl(raw: string | null | undefined): boolean {
  if (!raw) return false;
  try {
    const parsed = new URL(raw.trim());
    return parsed.protocol === "https:" || parsed.protocol === "http:";
  } catch {
    return false;
  }
}

/** Formats compact follower and engagement counts (`950`, `1.2K`, `3.4M`). */
export function formatCompactCount(n: number): string {
  if (!Number.isFinite(n) || n < 0) return "0";
  if (n < 1_000) return String(Math.floor(n));
  const formatUnit = (unit: number, suffix: string) => {
    const tenths = Math.floor((n * 10) / unit);
    if (tenths % 10 === 0 || tenths >= 100) {
      return `${Math.floor(tenths / 10)}${suffix}`;
    }
    return `${Math.floor(tenths / 10)}.${tenths % 10}${suffix}`;
  };
  if (n < 1_000_000) return formatUnit(1_000, "K");
  return formatUnit(1_000_000, "M");
}

function formatRelativeAge(isoInstant: string, nowMs: number): string | null {
  const parsed = Date.parse(isoInstant);
  if (!Number.isFinite(parsed)) return null;
  const diffSec = Math.max(0, Math.floor((nowMs - parsed) / 1000));
  if (diffSec < 60) return "just now";
  const mins = Math.floor(diffSec / 60);
  if (mins < 60) return mins === 1 ? "1 minute ago" : `${mins} minutes ago`;
  const hours = Math.floor(mins / 60);
  if (hours < 24) return hours === 1 ? "1 hour ago" : `${hours} hours ago`;
  const days = Math.floor(hours / 24);
  return days === 1 ? "1 day ago" : `${days} days ago`;
}

/** Formats author reach and engagement line (`1.2K followers · 3 hours ago · 40 likes`). */
export function formatXPostFacts(post: XReply, nowMs: number = Date.now()): string {
  const parts: string[] = [];
  if (typeof post.followers === "number") {
    parts.push(`${formatCompactCount(post.followers)} followers`);
  }
  if (post.posted_at) {
    const age = formatRelativeAge(post.posted_at, nowMs);
    if (age) parts.push(age);
  }
  if (typeof post.metrics?.likes === "number") {
    parts.push(`${formatCompactCount(post.metrics.likes)} likes`);
  }
  if (typeof post.metrics?.replies === "number") {
    parts.push(`${formatCompactCount(post.metrics.replies)} replies`);
  }
  return parts.join(" · ");
}

/** Returns the finder's validated `https://` intent URL or builds a safe X intent link. */
export function buildXIntentUrl(post: XReply, option: XReplyOption): string {
  if (option.intent_url && option.intent_url.toLowerCase().startsWith("https://") && isSafeWebUrl(option.intent_url)) {
    return option.intent_url;
  }
  return `https://x.com/intent/tweet?in_reply_to=${encodeURIComponent(post.post_id ?? "")}&text=${encodeURIComponent(option.text)}`;
}

export interface XReplyCardProps {
  artifact: TaskArtifact;
  compact?: boolean;
  onOpenExternal: (url: string) => void;
  onMarkPosted?: (artifactId: number, optionIndex: number) => Promise<void> | void;
}

/** Interactive X post and drafted reply option cards for Needs You, Task Detail, and Chat. */
export function XReplyCard({ artifact, compact = false, onOpenExternal, onMarkPosted }: XReplyCardProps) {
  const { pushToast } = useToast();
  const [copiedIdx, setCopiedIdx] = useState<number | null>(null);
  const [markingIdx, setMarkingIdx] = useState<number | null>(null);

  const post = artifact.x;
  if (!post) return null;

  const facts = formatXPostFacts(post);
  const postOpenable = isSafeWebUrl(post.post_url);
  const posted = post.posted;

  const handleReplyOnX = (option: XReplyOption) => {
    const url = buildXIntentUrl(post, option);
    fireAndForget(
      copyToClipboard(option.text).then(() => {
        pushToast({ title: "Copied: paste it in X", tone: "info" });
      }),
    );
    onOpenExternal(url);
  };

  const handleCopyOnly = (option: XReplyOption, idx: number) => {
    fireAndForget(
      copyToClipboard(option.text).then((ok) => {
        if (ok) {
          setCopiedIdx(idx);
          setTimeout(() => setCopiedIdx((cur) => (cur === idx ? null : cur)), 1500);
        }
      }),
    );
  };

  const handleMarkPosted = async (idx: number) => {
    if (!onMarkPosted || markingIdx !== null) return;
    setMarkingIdx(idx);
    try {
      await onMarkPosted(artifact.id, idx);
      pushToast({ title: "Marked reply as posted", tone: "success" });
    } catch (err) {
      pushToast({
        title: "Not marked posted",
        description: err instanceof Error ? err.message : "Could not mark reply as posted.",
        tone: "danger",
      });
    } finally {
      setMarkingIdx(null);
    }
  };

  return (
    <div data-testid={`x-reply-card-${artifact.id}`} className="flex flex-col gap-2.5 pt-1">
      {/* Source X post summary */}
      <button
        type="button"
        disabled={!postOpenable}
        onClick={() => {
          if (postOpenable && post.post_url) onOpenExternal(post.post_url);
        }}
        className={cn("flex flex-col gap-0.5 text-left", postOpenable ? "cursor-pointer hover:opacity-85" : "cursor-default")}
      >
        <div className="truncate text-list font-semibold text-[var(--eh-text)]">
          Reply to @{post.author ?? "post"}
          {post.author_name ? ` · ${post.author_name}` : ""}
        </div>
        {facts && <div className="truncate text-caption text-[var(--eh-text-faint)]">{facts}</div>}
        {post.post_text && (
          <p className={cn("mt-0.5 text-list text-[var(--eh-text-muted)]", compact ? "line-clamp-2" : "line-clamp-6")}>{post.post_text}</p>
        )}
      </button>

      {/* Pre-post verification callout */}
      {!posted && post.check && (
        <div className="flex items-start gap-1.5 rounded-[var(--eh-radius-md)] bg-[var(--eh-warn-soft)] px-2.5 py-2 text-caption font-medium text-[var(--eh-warn-text)]">
          <Icon name="alert-triangle" className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
          <span>{post.check}</span>
        </div>
      )}

      {/* Drafted Reply Options */}
      <div className="flex flex-col gap-2">
        {(post.replies ?? []).map((option, idx) => {
          const used = posted?.option === idx;
          const dimmed = Boolean(posted) && !used;
          const metaLabel = [option.label, option.style].filter(Boolean).join(" · ");

          return (
            <div
              key={`${artifact.id}-opt-${idx}`}
              data-testid={`x-reply-option-${artifact.id}-${idx}`}
              className={cn(
                "flex flex-col gap-2 rounded-[12px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3",
                dimmed && "opacity-50",
              )}
            >
              {metaLabel && <div className="text-caption font-semibold text-[var(--eh-text-muted)]">{metaLabel}</div>}
              <div className="whitespace-pre-wrap text-list text-[var(--eh-text)]">{option.text}</div>
              {option.why && <div className="text-caption text-[var(--eh-text-muted)]">{option.why}</div>}

              {used ? (
                <div className="inline-flex items-center gap-1.5 text-caption font-medium text-[var(--eh-success-text)]">
                  <Icon name="check-circle" className="h-3.5 w-3.5" aria-hidden="true" />
                  <span>Posted</span>
                </div>
              ) : (
                !posted && (
                  <div className="flex flex-wrap items-center gap-2 pt-0.5">
                    <Button
                      size="sm"
                      variant="primary"
                      iconLeft={<Icon name="reply" className="h-3.5 w-3.5" aria-hidden="true" />}
                      onClick={(e) => {
                        e.stopPropagation();
                        handleReplyOnX(option);
                      }}
                    >
                      Reply on X
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      iconLeft={
                        copiedIdx === idx ? (
                          <Icon name="check" className="h-3.5 w-3.5 text-[var(--eh-success)]" aria-hidden="true" />
                        ) : (
                          <Icon name="copy" className="h-3.5 w-3.5" aria-hidden="true" />
                        )
                      }
                      onClick={(e) => {
                        e.stopPropagation();
                        handleCopyOnly(option, idx);
                      }}
                    >
                      {copiedIdx === idx ? "Copied" : "Copy"}
                    </Button>
                    {onMarkPosted && (
                      <Button
                        size="sm"
                        variant="secondary"
                        loading={markingIdx === idx}
                        disabled={markingIdx !== null}
                        onClick={(e) => {
                          e.stopPropagation();
                          handleMarkPosted(idx).catch(() => undefined);
                        }}
                      >
                        Posted
                      </Button>
                    )}
                  </div>
                )
              )}
            </div>
          );
        })}
      </div>

      {/* Top winning replies in the thread (expanded mode) */}
      {!compact && post.room && (post.room.top_replies ?? []).length > 0 && (
        <div className="flex flex-col gap-1.5 rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] p-2.5">
          <div className="text-caption font-semibold text-[var(--eh-text-muted)]">
            {post.room.winners_pattern ? `Winning there: ${post.room.winners_pattern}` : "Winning there"}
          </div>
          {(post.room.top_replies ?? []).slice(0, 3).map((top, idx) => {
            const canOpen = isSafeWebUrl(top.url);
            return (
              <button
                key={`${artifact.id}-top-${idx}`}
                type="button"
                disabled={!canOpen}
                onClick={() => {
                  if (top.url && canOpen) onOpenExternal(top.url);
                }}
                className={cn(
                  "line-clamp-2 text-left text-caption text-[var(--eh-text-muted)]",
                  canOpen ? "cursor-pointer hover:text-[var(--eh-text)]" : "cursor-default",
                )}
              >
                <span className="font-semibold text-[var(--eh-text)]">@{top.author}</span>
                {typeof top.likes === "number" ? ` · ${formatCompactCount(top.likes)} likes` : ""} {top.text}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
