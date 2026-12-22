export type ScreenAccessMode = "view_only" | "interactive";

export type ScreenSidecarState = "stopped" | "running" | "closed";

export type ScreenControlState = "observing" | "owner_in_control" | "agent_in_control";

export type ScreenPrincipalKind = "human" | "agent";

export interface ScreenPrincipalDto {
  kind: ScreenPrincipalKind;
  id: string;
}

export interface ScreenViewerTokenClaimsDto {
  tokenId: string;
  vmId: string;
  sessionId: string;
  viewerId: string;
  principal: ScreenPrincipalDto;
  mode: ScreenAccessMode;
  issuedAt: number;
  expiresAt: number;
}

export interface SignedViewerTokenDto {
  claims: ScreenViewerTokenClaimsDto;
  mac: string;
}

export type ScreenVideoCodec = "h264" | "vp8" | "vp9" | "av1";

export type ScreenControlNoticeKind =
  | "control_granted"
  | "control_revoked"
  | "owner_preempted"
  | "control_released"
  | "view_only_mode"
  | "sidecar_starting"
  | "sidecar_sleeping"
  | "session_closing";

export interface ScreenControlNoticeDto {
  kind: ScreenControlNoticeKind;
  controller?: string | null;
  controllerPrincipal?: ScreenPrincipalDto | null;
  reason?: string | null;
}

export type ScreenSignalMessageDto =
  | { type: "offer"; sdp: string }
  | { type: "answer"; sdp: string }
  | { type: "ice_candidate"; candidate: string; sdpMid?: string | null; sdpMlineIndex?: number | null }
  | { type: "viewport_resize"; width: number; height: number; scaleFactorPct: number }
  | {
      type: "quality_profile";
      codec: ScreenVideoCodec;
      maxFps: number;
      minBitrateKbps: number;
      maxBitrateKbps: number;
      keyframeIntervalSecs: number;
    }
  | {
      type: "control_notice";
      kind: ScreenControlNoticeKind;
      controller?: string | null;
      controllerPrincipal?: ScreenPrincipalDto | null;
      reason?: string | null;
    }
  | { type: "heartbeat"; clientTs: number; rttMs?: number | null };

export interface ScreenAttachedViewerDto {
  viewerId: string;
  principal: ScreenPrincipalDto;
  mode: ScreenAccessMode;
  attachedAt: number;
  leaseExpiresAt: number;
  lastHeartbeatAt: number;
  isController: boolean;
}

export interface CreateScreenSessionRequest {
  vmId: string;
  viewerId?: string;
  mode?: ScreenAccessMode;
  ttlSecs?: number;
  displayBind?: string;
  width?: number;
  height?: number;
  maxFps?: number;
  enableWebrtc?: boolean;
  maxConcurrentViewers?: number;
  attachAgentViewerId?: string;
  agentStartsInControl?: boolean;
}

export interface ScreenSessionSnapshot {
  id: string;
  vmId: string;
  owner: string;
  sidecarState: ScreenSidecarState;
  displayBind: string;
  width: number;
  height: number;
  maxFps: number;
  enableWebrtc: boolean;
  controlState: ScreenControlState;
  activeController?: string | null;
  activeControllerPrincipal?: ScreenPrincipalDto | null;
  preemptedController?: string | null;
  activeViewerCount: number;
  maxConcurrentViewers: number;
  viewers: ScreenAttachedViewerDto[];
  createdAt: string;
  updatedAt: string;
}

export interface CreateScreenSessionResponse {
  session: ScreenSessionSnapshot;
  viewerToken: SignedViewerTokenDto;
  signalingEndpoint: string;
  transport: string;
}

export interface ScreenSessionsPage {
  sessions: ScreenSessionsPageItem[];
}

export type ScreenSessionsPageItem = ScreenSessionSnapshot;

export interface ScreenSignalRequest {
  viewerId: string;
  viewerToken?: SignedViewerTokenDto;
  seq: number;
  sentAt?: number;
  message: ScreenSignalMessageDto;
}

export interface ScreenSignalResponse {
  accepted: boolean;
  seq: number;
  tokenRedeemed: boolean;
  session: ScreenSessionSnapshot;
  reply?: ScreenSignalMessageDto | null;
  notices?: ScreenControlNoticeDto[];
}

export interface ScreenControlActionRequest {
  viewerId: string;
  viewerToken?: SignedViewerTokenDto;
}

export interface ScreenControlActionResponse {
  session: ScreenSessionSnapshot;
  notices?: ScreenControlNoticeDto[];
}

export interface CloseScreenSessionResponse {
  id: string;
  closed: boolean;
  session: ScreenSessionSnapshot;
  notices?: ScreenControlNoticeDto[];
}

export interface LiveScreenSessionBrief {
  id: string;
  vmId: string;
  sidecarState: ScreenSidecarState;
  controlState: ScreenControlState;
  activeViewerCount: number;
  updatedAt: string;
}

export interface LiveScreenStateSummary {
  activeSessions: number;
  totalViewers: number;
  ownerInControlCount: number;
  sessions?: LiveScreenSessionBrief[];
}
