/**
 * Thin bridge inside `apps/mobile/src/plugins/agents/` re-exporting pure mention text utilities
 * and lazy UI hosts from `@opensecond/ext-agents/mobile` so Core chat components never import
 * `@opensecond/ext-agents` or `@opensecond/bot-icons` directly.
 */
import { lazy } from "react";
export {
  FSI,
  NBSP,
  PDI,
  RTL_RE,
  applyMentionTextChange,
  findMentionSpans,
  formatMentionToken,
  handleOf,
  insertMention,
  mentionAt,
  mentionCandidates,
  mentionDirection,
  prepareMentionTextForSend,
  replyingTo,
  snapSelectionOutsideMentions,
  tidyMentionText,
  type MentionCandidate,
} from "@opensecond/ext-agents/mobile";

export const LazyAgentsMentionList = lazy(async () => {
  const mod = await import("./runtime");
  return { default: mod.AgentsMentionListHost };
});

export const LazyAgentsConfigSheet = lazy(async () => {
  const mod = await import("./runtime");
  return { default: mod.AgentsConfigSheetHost };
});

export const LazyAgentsHatchBotSheet = lazy(async () => {
  const mod = await import("./runtime");
  return { default: mod.AgentsHatchBotSheetHost };
});

export const LazyAgentsLivingHairBot = lazy(async () => {
  const mod = await import("./runtime");
  return { default: mod.AgentsLivingHairBotHost };
});
