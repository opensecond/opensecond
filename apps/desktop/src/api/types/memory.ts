/** TypeScript client DTOs matching `/api/plugins/memory/*` OpenAPI schemas (`ADR 0042` Phase 2b). */

export interface MemoryConfigView {
  turnContextEnabled: boolean;
  afterTurnLearningEnabled: boolean;
  signalObservationEnabled: boolean;
  autoMatchFacts: boolean;
  autoMatchEpisodes: boolean;
  contextTokenBudget: number;
}

export interface MemoryConfigUpdateRequest {
  turnContextEnabled?: boolean;
  afterTurnLearningEnabled?: boolean;
  signalObservationEnabled?: boolean;
  autoMatchFacts?: boolean;
  autoMatchEpisodes?: boolean;
  contextTokenBudget?: number;
}

export interface MemoryFactsStatsView {
  total: number;
  confirmed: number;
  pending: number;
  pinned: number;
  hidden: number;
  sensitive: number;
  tombstones: number;
  superseded?: number;
}

export interface MemoryCognitionSummaryView {
  activeClaims: number;
  supersededClaims: number;
  heldClaims: number;
  contestedClaims: number;
  openConflicts: number;
  lowTrustFacts: number;
  groundingReceipts: number;
  revisionReceipts: number;
  rejectedByEntrenchment: number;
}

export interface MemoryMnemonicSummaryView {
  concepts: number;
  links: number;
  retentionItems: number;
  dueItems: number;
  belowThresholdItems: number;
  reviewsRecorded: number;
  hasPrerequisiteCycle: boolean;
}

export interface MemoryLearningStatsView {
  lessons: number;
  activeTrials: number;
  recentCorrections: number;
  untriagedCandidates: number;
}

export interface MemoryRecallStatsView {
  indexedDocs: number;
  embeddedDocs: number;
  hasEmbedder: boolean;
  embedModel?: string | null;
}

export interface MemoryProfilePreviewView {
  day: string;
  estimatedTokens: number;
  eligibleFacts: number;
  markdown: string;
}

export interface MemoryCueView {
  cueId: string;
  title: string;
  content: string;
  factId?: string | null;
  roomId?: number | null;
  spaceId?: number | null;
  shared?: boolean;
  priority: number;
  includeInContext: boolean;
  source: string;
  createdAt: number;
  updatedAt: number;
}

export interface MemoryCueActionRequest {
  action: "upsert" | "delete" | (string & {});
  cueId?: string;
  title?: string;
  content?: string;
  factId?: string;
  roomId?: number;
  spaceId?: number;
  shared?: boolean;
  priority?: number;
  includeInContext?: boolean;
}

export interface MemoryObservationView {
  observationId: string;
  kind: string;
  roomId?: number | null;
  taskId?: number | null;
  summary: string;
  createdAt: number;
}

export interface MemoryObservationsQuery {
  kind?: string;
  limit?: number;
}

export interface MemoryObservationsResponse {
  observations: MemoryObservationView[];
}

export interface MemorySummaryResponse {
  pluginId: string;
  config: MemoryConfigView;
  facts: MemoryFactsStatsView;
  learning: MemoryLearningStatsView;
  recall: MemoryRecallStatsView;
  profile: MemoryProfilePreviewView;
  cuesCount: number;
  observationsCount: number;
  contextFramesServed: number;
  turnsObserved: number;
  taskEventsObserved: number;
  signalEventsObserved: number;
  searchesObserved: number;
  episodesPushed: number;
  cognition?: MemoryCognitionSummaryView;
  mnemonic?: MemoryMnemonicSummaryView;
  activeCues: MemoryCueView[];
  recentObservations: MemoryObservationView[];
}

export interface MemoryProfileQuery {
  project?: string;
  spaceId?: number;
  persistSnapshot?: boolean;
}

export interface MemoryProfileResponse {
  day: string;
  estimatedTokens: number;
  eligibleFacts: number;
  profileMarkdown: string;
  projectSlice: string;
  promptSection: string;
  snapshotId?: string | null;
}

export interface MemoryRecallSearchRequest {
  query: string;
  limit?: number;
  source?: string;
  since?: string;
  until?: string;
  withoutNotes?: boolean;
  roomId?: number;
  spaceId?: number;
}

export interface MemoryRecallHitView {
  id: number;
  source: string;
  reference: string;
  title: string;
  text: string;
  place: string;
  trust: string;
  at?: string | null;
  spaceId?: number | null;
  retrievability?: number | null;
  graphBoost?: number | null;
}

export interface MemoryRecallSearchResponse {
  query: string;
  meaning: boolean;
  indexed: number;
  embedded: number;
  latencyMs: number;
  hits: MemoryRecallHitView[];
}

export interface MemoryGroundingReceiptView {
  receiptId: string;
  factId?: string | null;
  claimId: string;
  entityId: string;
  slotKey: string;
  speaker: string;
  sourceRef: string;
  authority: string;
  polarity: string;
  groundingStatus: string;
  confidence: number;
  value: string;
  decisionId?: string | null;
  at: number;
}

export interface MemoryGroundingQuery {
  factId?: string;
  status?: string;
  limit?: number;
}

export interface MemoryGroundingResponse {
  receipts: MemoryGroundingReceiptView[];
  total: number;
}

export interface MemoryRevisionReceiptView {
  receiptId: string;
  factId?: string | null;
  claimId: string;
  slotKey: string;
  outcome: string;
  authority: string;
  speaker: string;
  sourceRef: string;
  supersededBy?: string | null;
  supersededIds: string[];
  incumbentId?: string | null;
  conflictId?: string | null;
  reason: string;
  at: number;
}

export interface MemoryRevisionsQuery {
  factId?: string;
  outcome?: string;
  limit?: number;
}

export interface MemoryConflictContenderView {
  claimId: string;
  factId?: string | null;
  value: string;
  authority: string;
  confidence: number;
  sources: string[];
}

export interface MemoryConflictView {
  conflictId: string;
  slotKey: string;
  openedAt: number;
  contenders: MemoryConflictContenderView[];
}

export interface MemoryRevisionsResponse {
  receipts: MemoryRevisionReceiptView[];
  openConflicts: MemoryConflictView[];
  total: number;
}

export interface MemoryConflictResolveRequest {
  conflictId: string;
  winningClaimId: string;
  note?: string;
}

export type MemoryConceptLinkKind = "requires" | "solves" | "contrasts_with" | "part_of" | "extends" | (string & {});

export interface MemoryGraphQuery {
  spaceId?: number;
  conceptId?: string;
  maxHops?: number;
}

export interface MemoryConceptNodeView {
  conceptId: string;
  scopeId: string;
  spaceId?: number | null;
  shared: boolean;
  factId?: string | null;
  title: string;
  intuition: string;
  formalAnchor?: string | null;
  whereItBreaks?: string | null;
  topics: string[];
  retrievability?: number | null;
  health: string;
  belowThreshold: boolean;
  prerequisitesReady: boolean;
  unreadyPrerequisites: string[];
  updatedAt: number;
}

export interface MemoryConceptLinkView {
  scopeId: string;
  spaceId?: number | null;
  shared: boolean;
  fromConceptId: string;
  toConceptId: string;
  kind: MemoryConceptLinkKind;
  weight: number;
  rationale?: string | null;
  createdAt: number;
  updatedAt: number;
}

export interface MemoryGraphResponse {
  scopeId?: string | null;
  spaceId?: number | null;
  centerConceptId?: string | null;
  hasPrerequisiteCycle: boolean;
  nodes: MemoryConceptNodeView[];
  links: MemoryConceptLinkView[];
}

export interface MemoryGraphLinkRequest {
  fromConceptId: string;
  toConceptId: string;
  kind: MemoryConceptLinkKind;
  weight?: number;
  rationale?: string;
  spaceId?: number;
  shared?: boolean;
  fromTitle?: string;
  toTitle?: string;
}

export type MemoryRetentionHealth = "new" | "solid" | "fading" | "due" | (string & {});
export type MemoryRetentionOutcome = "boost" | "easy" | "good" | "hard" | "again" | "ignore" | (string & {});

export interface MemoryRetentionQuery {
  spaceId?: number;
  belowThreshold?: boolean;
  health?: MemoryRetentionHealth;
  limit?: number;
}

export interface MemoryRetentionItemView {
  itemId: string;
  scopeId: string;
  spaceId?: number | null;
  shared: boolean;
  factId?: string | null;
  title: string;
  difficulty?: number | null;
  stabilityDays?: number | null;
  retrievability?: number | null;
  health: MemoryRetentionHealth;
  priorityFloor: number;
  belowThreshold: boolean;
  reviewCount: number;
  lapses: number;
  ignoreCount: number;
  manualBoostCount: number;
  lastOutcome?: MemoryRetentionOutcome | null;
  lastReviewAt?: number | null;
  nextDueAt?: number | null;
  overdueDays: number;
}

export interface MemoryRetentionResponse {
  items: MemoryRetentionItemView[];
  total: number;
  belowThresholdCount: number;
  dueCount: number;
}

export interface MemoryRetentionReviewRequest {
  outcome: MemoryRetentionOutcome;
  spaceId?: number;
  priorityFloor?: number;
  note?: string;
}

export interface MemoryRetentionReviewResponse {
  reviewId: string;
  item: MemoryRetentionItemView;
  outcome: MemoryRetentionOutcome;
  rating: string;
  elapsedDays: number;
  retrievabilityBefore: number;
  nextIntervalDays: number;
  stabilityRatio?: number | null;
  reviewedAt: number;
}
