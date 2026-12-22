/** ISO 8601 instant string. */
export type Instant = string;

/** Calendar day ("YYYY-MM-DD"). */
export type Day = string;

export interface Reply {
  ok?: boolean;
  error?: string;
}

export interface HealthResponse {
  ok: boolean;
}

export interface ConnectProbeResponse {
  id: string;
  publicKey: string;
  via: string;
  local: string;
  host: string;
  signature: string;
}

export interface AuthDevice {
  id: number;
  name?: string | null;
  model?: string | null;
  created?: Instant | null;
  lastSeen?: Instant | null;
  seen?: Instant | null;
}

export interface AuthInfo {
  mode: "report" | "enforce" | (string & {});
  bound: boolean;
  devices?: AuthDevice[];
}

export interface AuthStatus extends AuthInfo {
  signedIn: boolean;
  version?: string | null;
}

export interface PairRequest {
  code: string;
  name?: string;
  model?: string;
  install?: string;
}

export interface MachineIdentity {
  id: string;
  publicKey: string;
}

export interface AuthReply {
  ok: boolean;
  status: number;
  error?: string | null;
  access?: string | null;
  refresh?: string | null;
  device?: number | null;
  expires?: Instant | null;
  machine?: MachineIdentity | null;
}

export interface PairingCode {
  ok: boolean;
  code: string;
  expires: Instant;
  link?: string;
}

export interface LinkStatementRequest {
  account: string;
  relayDomain: string;
}

export interface SignedLink {
  publicKey: string;
  name: string;
  account: string;
  relayDomain: string;
  time: number;
  signature: string;
  /** Not signed: the account's choice. A Home when left out. */
  role?: "home" | "device";
  /** For a Device, the Home it joins. */
  homeMachineId?: string;
}

export interface LinkedMachine {
  id: string;
  publicKey: string;
  name: string;
  relayUrl: string;
  connected: boolean;
  lastSeen: number | null;
  linkedAt: number;
  /** `home` or `device`; left out by directories before roles: a Home. */
  role?: string;
  homeMachineId?: string | null;
  gatewayUrl?: string | null;
  region?: string | null;
}
