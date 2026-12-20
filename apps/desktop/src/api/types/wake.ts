/** TypeScript client DTOs matching `/api/plugins/wake/*` OpenAPI schemas. */

export type WakeMode = "off" | "shadow" | "active";

export interface WakeConfigView {
  mode: WakeMode;
  baseCost: number;
  quietHoursPenalty: number;
  askEnabled: boolean;
  askEffort: number;
  actGain: number;
  wrongActCost: number;
  missCost: number;
  askMinStakes: number;
  actThreshold: number;
  askThreshold: number;
  forgetting: boolean;
  forgettingHalfLifeSecs: number;
  cusumThreshold: number;
  alwaysWakeKinds: string[];
  digestAfterSecs: number;
  minFitSamples: number;
}

export interface WakeConfigUpdate {
  mode?: WakeMode | null;
  baseCost?: number | null;
  quietHoursPenalty?: number | null;
  askEnabled?: boolean | null;
  askEffort?: number | null;
  actGain?: number | null;
  wrongActCost?: number | null;
  missCost?: number | null;
  askMinStakes?: number | null;
  forgetting?: boolean | null;
  alwaysWakeKinds?: string[] | null;
  digestAfterSecs?: number | null;
}

export interface WakeWindowQuery {
  days?: number;
  limit?: number;
}

export interface WakeScoreView {
  joined: number;
  replied: number;
  worked: number;
  realNoReplyRate?: number | null;
  wouldWake: number;
  wouldAsk: number;
  wouldDefer: number;
  wouldDrop: number;
  appliedAsk: number;
  askReplied: number;
  askNoReply: number;
  trueWakes: number;
  wastedWakes: number;
  missed: number;
  saved: number;
  precision?: number | null;
  recall?: number | null;
  randomPrecision?: number | null;
}

export interface WakeSourceView {
  source: string;
  posterior: number;
  effectivePosterior: number;
  acted: number;
  noReply: number;
  thresholdOffset: number;
  effectiveThresholdOffset: number;
  weightedActed: number;
  weightedNoReply: number;
  cusumUp: number;
  cusumDown: number;
  changePoints: number;
  lastUpdatedAt?: number | null;
}

export interface WakeSummaryResponse {
  config: WakeConfigView;
  days: number;
  receipts: number;
  score: WakeScoreView;
  sources: WakeSourceView[];
}

export interface WakeEventView {
  eventId: number;
  kind: string;
  decision: string;
  p: number;
  alpha: number;
  benefit: number;
  threshold: number;
  reason: string;
}

export interface WakeReceiptView {
  id: string;
  roomId: number;
  at: number;
  mode: WakeMode;
  verdict: string;
  applied: string;
  overrideReason?: string | null;
  benefit: number;
  measuredCost: number;
  baseCost: number;
  quiet: boolean;
  messageId?: number | null;
  outcome?: string | null;
  toolCount?: number | null;
  events: WakeEventView[];
}

export interface WakeReceiptsResponse {
  receipts: WakeReceiptView[];
}

export interface WakeRandomView {
  precision: number;
  recall: number;
  expectedLoss: number;
}

export interface WakeConfusionView {
  trueWakes: number;
  wastedWakes: number;
  missed: number;
  saved: number;
  precision?: number | null;
  recall?: number | null;
}

export interface WakeFitResponse {
  days: number;
  samples: number;
  minSamples: number;
  daytimeSamples: number;
  quietSamples: number;
  canApply: boolean;
  currentBaseCost: number;
  currentQuietHoursPenalty: number;
  baseCost?: number | null;
  quietHoursPenalty?: number | null;
  current: WakeConfusionView;
  fitted: WakeConfusionView;
  wakeAll: WakeConfusionView;
  random: WakeRandomView;
  currentLoss: number;
  fittedLoss: number;
}

export interface WakeFitApplyRequest {
  days?: number | null;
  minSamples?: number | null;
  applyBaseCost?: boolean | null;
  applyQuietHoursPenalty?: boolean | null;
  requireImprovement?: boolean | null;
}

export interface WakeFitApplyResponse {
  applied: boolean;
  days: number;
  samples: number;
  minSamples: number;
  appliedBaseCost?: number | null;
  appliedQuietHoursPenalty?: number | null;
  previousBaseCost: number;
  previousQuietHoursPenalty: number;
  currentLoss: number;
  fittedLoss: number;
  config: WakeConfigView;
}
