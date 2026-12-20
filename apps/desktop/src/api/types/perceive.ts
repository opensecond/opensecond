export type PerceiveBackendKind = "disabled" | "local_llama_cpp" | "hosted_http";

export interface PerceiveConfigView {
  backend: PerceiveBackendKind;
  injectTurnContext: boolean;
  observeTurns: boolean;
  modelId: string;
  modelVersion: string;
  quantization?: string | null;
  localEndpointUrl?: string | null;
  hostedEndpointUrl?: string | null;
  apiKeyEnv?: string | null;
  modelPath?: string | null;
  expectedSha256?: string | null;
  manifestPath?: string | null;
  calibrationPath?: string | null;
  inferenceTimeoutMs: number;
  maxContextTokens: number;
}

export interface PerceiveConfigUpdateRequest {
  backend?: PerceiveBackendKind;
  injectTurnContext?: boolean;
  observeTurns?: boolean;
  modelId?: string;
  modelVersion?: string;
  quantization?: string;
  localEndpointUrl?: string;
  hostedEndpointUrl?: string;
  apiKeyEnv?: string;
  modelPath?: string;
  expectedSha256?: string;
  manifestPath?: string;
  calibrationPath?: string;
  inferenceTimeoutMs?: number;
  maxContextTokens?: number;
}

export interface PerceiveBackendStatusView {
  kind: PerceiveBackendKind;
  label: string;
  configured: boolean;
  reachable: boolean;
  latencyMs?: number | null;
  detail: string;
}

export interface PerceiveCalibrationView {
  loaded: boolean;
  source: string;
  calibrationPath?: string | null;
  calibrationSha256?: string | null;
  schemaVersion?: number | null;
  modelId?: string | null;
  modelVersion?: string | null;
  ggufSha256?: string | null;
  tauLow: number;
  tauHigh: number;
  targetRiskAlpha?: number;
  calibrationN?: number;
  plattSlope: number;
  plattIntercept: number;
  plattL2Reg?: number;
  minMutationMargin: number;
  confidenceFeature: string;
  onlineUpdates: number;
}

export interface PerceiveArtifactStatusView {
  weightsBundled: boolean;
  recommendedModelId: string;
  recommendedModelVersion: string;
  recommendedQuantizations: string[];
  modelPath?: string | null;
  expectedSha256?: string | null;
  actualSha256?: string | null;
  sizeBytes?: number | null;
  verified: boolean;
  manifestLoaded: boolean;
  manifestPath?: string | null;
  manifestSha256?: string | null;
  manifestModelId?: string | null;
  manifestVersion?: string | null;
  manifestSchemaVersion?: number | null;
  error?: string | null;
}

export interface PerceiveGroundingStatusView {
  active: boolean;
  consumers: string[];
  packetsEmitted: number;
  packetsDelivered: number;
  inactiveReason?: string | null;
}

export interface PerceiveTelemetryView {
  totalDecisions: number;
  acceptedLocal: number;
  escalated: number;
  abstained: number;
  mutatedClaims: number;
  quarantinedClaims: number;
  saturationWarnings: number;
  backendFailures: number;
  feedbackUpdates: number;
}

export interface PerceiveSummaryResponse {
  pluginId: string;
  config: PerceiveConfigView;
  backend: PerceiveBackendStatusView;
  calibration: PerceiveCalibrationView;
  artifact: PerceiveArtifactStatusView;
  grounding?: PerceiveGroundingStatusView;
  telemetry: PerceiveTelemetryView;
  storedDecisionsCount: number;
}

export interface PerceiveProbeResponse {
  backend: PerceiveBackendStatusView;
  calibrationLoaded: boolean;
  artifactVerified: boolean;
  groundingActive: boolean;
  artifactError?: string | null;
  checkedAt: number;
}

export interface PerceiveCalibrationReloadRequest {
  modelPath?: string;
  expectedSha256?: string;
  manifestPath?: string;
  calibrationPath?: string;
  resetOnlinePlatt?: boolean;
}

export interface PerceiveCalibrationReloadResponse {
  reloaded: boolean;
  onlinePlattReset: boolean;
  calibration: PerceiveCalibrationView;
  artifact: PerceiveArtifactStatusView;
  grounding: PerceiveGroundingStatusView;
}

export interface PerceiveDecisionsQuery {
  roomId?: number;
  limit?: number;
}

export interface PerceiveDecisionView {
  decisionId: string;
  envelopeId: string;
  scope: string;
  roomId?: number | null;
  socialTone: string;
  summaryNotes: string;
  dialogueAct?: string | null;
  modality?: string | null;
  cascadeAction: string;
  calibratedConfidence: number;
  rawConfidenceScore: number;
  mutationGateMargin: number;
  mutatedClaims: number;
  quarantinedClaims: number;
  requiresEscalation: boolean;
  saturated: boolean;
  latencyMs?: number | null;
  createdAt: number;
}

export interface PerceiveDecisionsResponse {
  decisions: PerceiveDecisionView[];
}

export interface PerceiveOpenProposalInput {
  proposalId: string;
  proposer: string;
  text: string;
}

export interface PerceiveAnalyzeRequest {
  roomId?: number;
  senderName?: string;
  text: string;
  openProposals?: PerceiveOpenProposalInput[];
  persist?: boolean;
}

export interface PerceiveClaimView {
  entity: string;
  attribute: string;
  value: string;
  polarity: string;
  evidenceQuote: string;
  evidenceSpanStart: number;
  evidenceSpanEnd: number;
}

export interface PerceiveAnalyzeResponse {
  decision: PerceiveDecisionView;
  acceptedClaims: PerceiveClaimView[];
  wakeCategory: string;
  modelId: string;
  gbnfConstrained: boolean;
}

export interface PerceiveFeedbackRequest {
  roomId?: number;
  decisionId: string;
  wasCorrect: boolean;
}

export interface PerceiveFeedbackResponse {
  decisionId: string;
  scope: string;
  wasCorrect: boolean;
  feedbackCount: number;
  plattSlope: number;
  plattIntercept: number;
}

export interface PerceiveGrammarResponse {
  schemaVersion: number;
  recommendedModelId: string;
  recommendedModelVersion: string;
  recommendedQuantizations: string[];
  weightsBundled: boolean;
  gbnfGrammar: string;
  jsonSchema: unknown;
}
