import { Icon } from "@/design-system/index.ts";
import { createElement } from "react";
import type { ChatMsg } from "@/api/types.ts";
import type { MenuEntry } from "@/design-system/index.ts";

export const EXPLAIN_QUOTE_MAX = 120;
export const MENU_LINKS_MAX = 3;

export interface ExtractedWebLink {
  label: string;
  url: string;
  host: string;
}

interface LinkSpan {
  start: number;
  label: string;
  url: string;
  end: number;
}

function findMarkdownLinks(text: string): LinkSpan[] {
  const spans: LinkSpan[] = [];
  let from = 0;
  while (from < text.length) {
    const open = text.indexOf("[", from);
    if (open < 0) break;
    from = open + 1;
    const close = text.indexOf("]", open + 1);
    if (close < 0) break;
    const nestedOpen = text.indexOf("[", open + 1);
    if ((nestedOpen >= 0 && nestedOpen < close) || close === open + 1 || text[close + 1] !== "(") {
      continue;
    }
    const end = text.indexOf(")", close + 2);
    if (end < 0) break;
    const inside = text.slice(close + 2, end);
    if (/\s/.test(inside)) continue;
    const start = open > 0 && text[open - 1] === "!" ? open - 1 : open;
    spans.push({
      start,
      label: text.slice(open + 1, close),
      url: inside,
      end: end + 1,
    });
    from = end + 1;
  }
  return spans;
}

function linkNamesItself(label: string, url: string): boolean {
  const bare = (raw: string) =>
    raw
      .replace(/^(https:\/\/|http:\/\/|mailto:)/i, "")
      .replace(/\/$/, "")
      .toLowerCase();
  return bare(label) === bare(url);
}

/** Expands `[label](url)` markdown links into readable text with optional parenthesized URLs. */
export function linksAsWords(markdown: string, withAddress: boolean): string {
  let out = "";
  let copied = 0;
  for (const span of findMarkdownLinks(markdown)) {
    out += markdown.slice(copied, span.start);
    out += span.label;
    if (withAddress && !linkNamesItself(span.label, span.url)) {
      const displayUrl = span.url.startsWith("mailto:") ? span.url.slice(7) : span.url;
      out += ` (${displayUrl})`;
    }
    copied = span.end;
  }
  out += markdown.slice(copied);
  return out;
}

/** Formats markdown message content cleanly for pasting into chat apps (`*bold*`, no ATX heading hashes). */
export function formatForPasting(markdown: string): string {
  const withLinks = linksAsWords(markdown, true).replace(/\*\*/g, "*");
  return withLinks
    .split("\n")
    .map((line) => {
      const match = /^(#{1,6})[ \t]+(.*)$/.exec(line);
      return match ? match[2]!.trimStart() : line;
    })
    .join("\n");
}

function stripTrailingLinkPunct(word: string): string {
  let trimmed = word;
  while (trimmed.length > 0 && /[.,;:!?'"\u201d\u2019]/.test(trimmed[trimmed.length - 1]!)) {
    trimmed = trimmed.slice(0, -1);
  }
  while (trimmed.endsWith(")")) {
    const opens = (trimmed.match(/\(/g) ?? []).length;
    const closes = (trimmed.match(/\)/g) ?? []).length;
    if (closes > opens) trimmed = trimmed.slice(0, -1);
    else break;
  }
  return trimmed;
}

function stripLeadingLinkPunct(word: string): string {
  return word.replace(/^[[(<"'\u201c\u2018]+/, "");
}

function parseWebLink(rawUrl: string): { copied: string; host: string } | null {
  if (rawUrl.toLowerCase().startsWith("mailto:")) {
    const address = rawUrl.slice(7);
    const host = address.split("@")[1] ?? address;
    return host ? { copied: address, host } : null;
  }
  const rest = rawUrl.match(/^https?:\/\/(.+)$/i)?.[1];
  if (!rest) return null;
  const host = rest.split(/[/?#]/)[0] ?? "";
  return host ? { copied: rawUrl, host } : null;
}

function stripInlineCodeSegments(text: string): string {
  return text.replace(/`+[^`]*`+/g, " ");
}

/** Extracts up to 3 unique `https:`, `http:`, `www.`, or `mailto:` links from a message. */
export function extractWebLinks(markdown: string): ExtractedWebLink[] {
  const rawCandidates: string[] = [];
  for (const span of findMarkdownLinks(markdown)) {
    rawCandidates.push(span.url);
  }
  const cleanedText = stripInlineCodeSegments(markdown.replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, " "));
  for (const token of cleanedText.split(/\s+/)) {
    const word = stripTrailingLinkPunct(stripLeadingLinkPunct(token));
    if (!word) continue;
    if (/^https?:\/\//i.test(word) || /^mailto:/i.test(word)) {
      rawCandidates.push(word);
    } else if (/^www\./i.test(word) && word.includes(".")) {
      rawCandidates.push(`https://${word}`);
    } else if (/^[^\s@]+@[^\s@.]+\.[^\s@]+$/.test(word)) {
      rawCandidates.push(`mailto:${word}`);
    }
  }

  const unique: { copied: string; host: string }[] = [];
  const seen = new Set<string>();
  for (const candidate of rawCandidates) {
    const parsed = parseWebLink(candidate);
    if (!parsed || seen.has(parsed.copied)) continue;
    seen.add(parsed.copied);
    unique.push(parsed);
    if (unique.length >= MENU_LINKS_MAX) break;
  }

  const count = unique.length;
  return unique.map((item) => ({
    label: count === 1 ? "Copy Link" : `Copy ${item.host}`,
    url: item.copied,
    host: item.host,
  }));
}

/** Builds a plain-language explanation request referencing the assistant answer. */
export function buildExplainSimplyPrompt(text: string): string | null {
  const trimmed = text.trim();
  if (!trimmed) return null;
  const words = linksAsWords(trimmed, false).replace(/\s+/g, " ").trim();
  if (!words) return null;
  const quote = Array.from(words).slice(0, EXPLAIN_QUOTE_MAX).join("");
  return `Explain this in simpler words, with a real example: “${quote}…”`;
}

/** Derives a concise initial task title from a room message. */
export function deriveBranchTaskTitle(text: string): string {
  const firstLine =
    text
      .split(/\r?\n/)
      .map((line) => line.trim())
      .find((line) => line.length > 0) ?? "Follow-up thread";
  const cleaned = firstLine.replace(/^[#*\-> ]+/, "");
  const title = cleaned.length > 0 ? cleaned : firstLine;
  const chars = Array.from(title);
  if (chars.length > 80) {
    return `${chars.slice(0, 80).join("")}…`;
  }
  return title;
}

export interface ExtraMessageMenuOptions {
  message: ChatMsg;
  onCopyLink: (url: string) => void;
  onExplainSimply?: (prompt: string) => void;
  onBranchAsTask?: (message: ChatMsg) => void;
}

/** Builds secondary context-menu additions: Copy Link(s), Explain simply, and Branch as task… */
export function buildExtraMessageMenuEntries({
  message,
  onCopyLink,
  onExplainSimply,
  onBranchAsTask,
}: ExtraMessageMenuOptions): MenuEntry[] {
  const entries: MenuEntry[] = [];
  const trimmed = message.text.trim();

  if (trimmed) {
    for (const [idx, link] of extractWebLinks(trimmed).entries()) {
      entries.push({
        id: `copy-link-${idx}`,
        label: link.label,
        icon: createElement(Icon, { name: "link", className: "h-3.5 w-3.5" }),
        onSelect: () => onCopyLink(link.url),
      });
    }

    if (!message.mine && onExplainSimply) {
      const prompt = buildExplainSimplyPrompt(trimmed);
      if (prompt) {
        entries.push({
          id: "explain-simply",
          label: "Explain simply",
          icon: createElement(Icon, { name: "message-text", className: "h-3.5 w-3.5" }),
          onSelect: () => onExplainSimply(prompt),
        });
      }
    }
  }

  if (onBranchAsTask) {
    entries.push(
      {
        kind: "separator",
        id: "branch-as-task-sep",
      },
      {
        id: "branch-as-task",
        label: "Branch as thread…",
        icon: createElement(Icon, { name: "git-branch", className: "h-3.5 w-3.5" }),
        onSelect: () => onBranchAsTask(message),
      },
    );
  }

  return entries;
}
