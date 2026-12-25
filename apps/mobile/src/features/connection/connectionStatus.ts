import type { ConnectivityDiagnosis } from "@/state/connection";
import type { IconName, TextTone } from "@/ui";

function hostOfUrl(url: string): string {
  try {
    return new URL(url).hostname || url;
  } catch {
    return url;
  }
}

export type ConnectionKind =
  "noInternet" | "slowConnecting" | "mobileFirstLite" | "homeAsleepLite" | "fallback" | "targetOffline" | "syncing" | "synced";

/** Kinds that say something can't be reached: no internet, slow connection, your home computer, or the device the room runs on. */
const UNREACHABLE: ReadonlySet<ConnectionKind> = new Set([
  "noInternet",
  "slowConnecting",
  "mobileFirstLite",
  "homeAsleepLite",
  "fallback",
  "targetOffline",
]);

/**
 * Whether the chat shows the pill: only while a computer it needs can't be reached (or none is linked). While all is well
 * the chat has nothing under its bar; what syncs is told on the pages that hold it (Tasks, Waiting, the diary).
 */
export function isUnreachable(status: Pick<ConnectionPillState, "kind"> | null): boolean {
  return status !== null && UNREACHABLE.has(status.kind);
}

export interface ConnectionStatusInput {
  hasServer: boolean;
  mobileFirstLite: boolean;
  diagnosis?: ConnectivityDiagnosis;
  offline: string | null;
  onFallback: boolean;
  fallbackChecking: boolean;
  fallbackStillDown: boolean;
  fallbackHost?: string | null;
  serverHost?: string | null;
  homeName: string;
  targetOfflineName?: string | null;
  targetWaiting?: boolean;
  queuedCount: number;
  flushing: boolean;
  lastSynced: number;
}

export interface ConnectionPillActions {
  showRetry?: boolean;
  showTryPrimary?: boolean;
  showOpenDevices?: boolean;
  showLinkComputer?: boolean;
  showDownloadLink?: boolean;
  showServerOnce?: boolean;
  showChangeTarget?: boolean;
  showFlushNow?: boolean;
  showDismissSynced?: boolean;
}

export interface ConnectionPillState {
  kind: ConnectionKind;
  tone: Extract<TextTone, "accent" | "warning" | "done">;
  icon: IconName;
  pillText: string;
  title: string;
  detail: string;
  tip?: string;
  queuedCount: number;
  actions: ConnectionPillActions;
}

function captureNoun(count: number): string {
  return count === 1 ? "item" : "items";
}

function queuedSuffix(count: number): string {
  return count > 0 ? ` · ${count} queued` : "";
}

/** Resolves all connection, fallback, Lite, pinned-device, and local sync states into one calm status pill. */
export function resolveConnectionStatus(input: ConnectionStatusInput): ConnectionPillState | null {
  const home = input.homeName.trim() || "Home";

  if (input.diagnosis === "offline_no_internet") {
    return {
      kind: "noInternet",
      tone: "warning",
      icon: "cloud-offline-outline",
      pillText: `No internet connection${queuedSuffix(input.queuedCount)}`,
      title: "No internet connection",
      detail:
        input.queuedCount > 0
          ? `Your phone appears to be offline. ${input.queuedCount} queued ${captureNoun(input.queuedCount)} and any new messages will send automatically once internet returns.`
          : "Your phone appears to be offline. Messages, notes, and tasks you capture stay saved here and send automatically once internet returns.",
      queuedCount: input.queuedCount,
      actions: {
        showRetry: true,
      },
    };
  }

  if (!input.hasServer) {
    return {
      kind: "mobileFirstLite",
      tone: "accent",
      icon: "sparkles-outline",
      pillText: `Ember Lite${queuedSuffix(input.queuedCount)}`,
      title: "Phone-first · Ember Lite",
      detail:
        input.queuedCount > 0
          ? `${input.queuedCount} queued ${captureNoun(input.queuedCount)} saved on this phone. Link a computer anytime to sync and unlock full tools.`
          : "Chat statelessly now and capture notes or tasks anytime. Link a computer later for synced memory and full tools.",
      tip: "Ready to connect your Mac, Windows, or Linux computer? Download OpenSecond or open Devices.",
      queuedCount: input.queuedCount,
      actions: {
        showLinkComputer: true,
        showDownloadLink: true,
        showOpenDevices: true,
      },
    };
  }

  if (input.diagnosis === "slow_connecting" && !input.onFallback) {
    return {
      kind: "slowConnecting",
      tone: "warning",
      icon: "refresh-outline",
      pillText: `Slow connection · Reconnecting…${queuedSuffix(input.queuedCount)}`,
      title: `Slow connection to ${home}`,
      detail:
        input.queuedCount > 0
          ? `Your connection is slow, so ${home} is taking longer to answer. ${input.queuedCount} queued ${captureNoun(input.queuedCount)} and any new messages stay saved here and send as soon as the connection clears.`
          : `Your connection is slow, so ${home} is taking longer to answer. Messages stay queued and deliver as soon as the connection clears.`,
      queuedCount: input.queuedCount,
      actions: {
        showRetry: true,
      },
    };
  }

  const homeUnreachable = input.diagnosis !== undefined ? input.diagnosis === "server_unreachable" : input.offline !== null;
  if (homeUnreachable && !input.onFallback) {
    return {
      kind: "homeAsleepLite",
      tone: "warning",
      icon: "moon-outline",
      pillText: `${home} is asleep · Ember Lite${queuedSuffix(input.queuedCount)}`,
      title: `${home} is asleep`,
      detail:
        input.queuedCount > 0
          ? `Chat statelessly in Ember Lite (${input.offline}). ${input.queuedCount} queued ${captureNoun(input.queuedCount)} will sync automatically when ${home} wakes.`
          : `Chat statelessly in Ember Lite (${input.offline}). Notes and tasks you capture stay saved here until ${home} wakes up.`,
      tip: "Tip: Add an always-on computer in Devices so your assistant stays awake when your laptop sleeps.",
      queuedCount: input.queuedCount,
      actions: {
        showRetry: true,
        showOpenDevices: true,
      },
    };
  }

  if (input.onFallback) {
    const primaryLabel = input.serverHost ? `${home} (${input.serverHost})` : home;
    return {
      kind: "fallback",
      tone: "warning",
      icon: "swap-horizontal-outline",
      pillText: input.fallbackChecking ? `Checking ${home}…` : `Using backup device${queuedSuffix(input.queuedCount)}`,
      title: `${primaryLabel} isn't answering`,
      detail: `Using backup device${input.fallbackHost ? ` (${input.fallbackHost})` : ""}.${
        input.fallbackStillDown ? " Home is still unreachable — try again later." : ""
      }`,
      queuedCount: input.queuedCount,
      actions: {
        showTryPrimary: true,
        showOpenDevices: true,
      },
    };
  }

  if (input.targetOfflineName) {
    const targetName = input.targetOfflineName.trim();
    return {
      kind: "targetOffline",
      tone: "warning",
      icon: "cloud-offline-outline",
      pillText: input.targetWaiting ? `Waiting for ${targetName}` : `${targetName} is offline`,
      title: input.targetWaiting ? `Waiting for ${targetName} to come back online` : `${targetName} is offline`,
      detail: "Turns hold until that device reconnects instead of switching quietly.",
      queuedCount: input.queuedCount,
      actions: {
        showServerOnce: true,
        showChangeTarget: true,
        showOpenDevices: true,
      },
    };
  }

  if (input.flushing || input.queuedCount > 0) {
    return {
      kind: "syncing",
      tone: "accent",
      icon: "refresh-outline",
      pillText: input.flushing ? `Syncing ${input.queuedCount} to ${home}…` : `${input.queuedCount} queued for ${home}`,
      title: input.flushing ? `Syncing with ${home}` : `Ready to sync with ${home}`,
      detail: input.flushing
        ? "Delivering notes and tasks captured while away."
        : `${home} is awake and ${input.queuedCount} queued ${captureNoun(input.queuedCount)} can flush now.`,
      queuedCount: input.queuedCount,
      actions: {
        showFlushNow: !input.flushing,
      },
    };
  }

  if (input.lastSynced > 0) {
    return {
      kind: "synced",
      tone: "done",
      icon: "checkmark-circle-outline",
      pillText: `Synced ${input.lastSynced} to ${home}`,
      title: `Synced with ${home}`,
      detail: `${input.lastSynced} ${captureNoun(input.lastSynced)} delivered automatically.`,
      queuedCount: 0,
      actions: {
        showDismissSynced: true,
      },
    };
  }

  return null;
}

export function formatServerHost(url: string | null | undefined): string | null {
  return url ? hostOfUrl(url) : null;
}
