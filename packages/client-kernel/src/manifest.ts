import type { ClientCommandDecl, ClientRouteDecl } from "./host.js";

/** Target client shells supported by a client plugin. */
export type ClientPlatform = "mobile" | "desktop" | "web";

/** Explicit capability declarations checked by the client microkernel before invoking privileged hooks. */
export type ClientCapability = "ui_slots" | "lifecycle" | "services" | "sync" | "storage" | "commands" | "events" | "routes";

const CLIENT_SLOT_KINDS = [
  "tab_bar",
  "sidebar_section",
  "right_rail",
  "settings_panel",
  "task_badge",
  "command_palette",
  "chat_message_action",
  "chat_header_action",
  "composer_action",
] as const;

const VALID_SLOT_KINDS = new Set<string>(CLIENT_SLOT_KINDS);

/** Well-known UI mount slots exposed by client shells. */
export type ClientSlotKind = (typeof CLIENT_SLOT_KINDS)[number];

/** VS Code-style lazy activation trigger declared by a client plugin manifest. */
export type ClientActivationEvent =
  "*" | "onBoot" | `onSlot:${ClientSlotKind}` | `onRoute:${string}` | `onCommand:${string}` | `onEvent:${string}`;

/** Static declaration for one UI slot contributed by a client plugin. */
export interface ClientUiSlotDecl {
  readonly slot: ClientSlotKind;
  readonly slotId: string;
  readonly title: string;
  readonly description?: string;
  readonly route?: string;
  readonly priority: number;
}

/** Static, serializable manifest describing a client microkernel plugin. */
export interface ClientPluginManifest {
  readonly id: string;
  readonly name: string;
  readonly version: string;
  readonly description: string;
  readonly platforms?: readonly ClientPlatform[];
  readonly capabilities: readonly ClientCapability[];
  readonly dependsOn?: readonly string[];
  readonly uiSlots?: readonly ClientUiSlotDecl[];
  readonly routes?: readonly ClientRouteDecl[];
  readonly commands?: readonly ClientCommandDecl[];
  readonly serverManaged?: boolean;
  readonly defaultEnabled?: boolean;
  readonly activationEvents?: readonly ClientActivationEvent[];
}

const KEBAB_ID_RE = /^[a-z][a-z0-9]*(?:-[a-z0-9]+)*$/;

function isValidActivationEvent(event: string): event is ClientActivationEvent {
  if (event === "*" || event === "onBoot") return true;
  if (event.startsWith("onSlot:")) {
    return VALID_SLOT_KINDS.has(event.slice("onSlot:".length));
  }
  for (const prefix of ["onRoute:", "onCommand:", "onEvent:"] as const) {
    if (event.startsWith(prefix)) {
      const target = event.slice(prefix.length);
      return target.length > 0 && target === target.trim();
    }
  }
  return false;
}

/** Raised when a plugin manifest violates the client microkernel contract. */
export class ManifestValidationError extends Error {
  readonly pluginId: string;

  constructor(pluginId: string, message: string) {
    super(`Invalid client plugin manifest "${pluginId}": ${message}`);
    this.name = "ManifestValidationError";
    this.pluginId = pluginId;
  }
}

/** Validates a static client plugin manifest and throws [`ManifestValidationError`] on any violation. */
export function validateClientManifest(manifest: ClientPluginManifest): void {
  const id = manifest.id.trim();
  if (id === "" || id !== manifest.id || !KEBAB_ID_RE.test(id)) {
    throw new ManifestValidationError(manifest.id, "id must be non-empty kebab-case (lowercase letters, digits, hyphens).");
  }
  if (manifest.name.trim() === "") {
    throw new ManifestValidationError(id, "name must be non-empty.");
  }
  if (manifest.version.trim() === "") {
    throw new ManifestValidationError(id, "version must be non-empty.");
  }

  const uiSlots = manifest.uiSlots ?? [];
  if (uiSlots.length > 0 && !manifest.capabilities.includes("ui_slots")) {
    throw new ManifestValidationError(id, 'plugins declaring uiSlots must include the "ui_slots" capability.');
  }

  const seenSlotIds = new Set<string>();
  for (const decl of uiSlots) {
    const slotId = decl.slotId.trim();
    if (slotId === "" || slotId !== decl.slotId) {
      throw new ManifestValidationError(id, "uiSlots entries must have a non-empty trimmed slotId.");
    }
    if (seenSlotIds.has(slotId)) {
      throw new ManifestValidationError(id, `duplicate slotId "${slotId}".`);
    }
    seenSlotIds.add(slotId);
    if (decl.title.trim() === "") {
      throw new ManifestValidationError(id, `uiSlot "${slotId}" must have a non-empty title.`);
    }
    if (!Number.isFinite(decl.priority)) {
      throw new ManifestValidationError(id, `uiSlot "${slotId}" priority must be a finite number.`);
    }
  }

  const routes = manifest.routes ?? [];
  if (routes.length > 0 && !manifest.capabilities.includes("routes")) {
    throw new ManifestValidationError(id, 'plugins declaring routes must include the "routes" capability.');
  }

  const seenRouteIds = new Set<string>();
  for (const decl of routes) {
    const routeId = decl.routeId.trim();
    if (routeId === "" || routeId !== decl.routeId) {
      throw new ManifestValidationError(id, "routes entries must have a non-empty trimmed routeId.");
    }
    if (seenRouteIds.has(routeId)) {
      throw new ManifestValidationError(id, `duplicate routeId "${routeId}".`);
    }
    seenRouteIds.add(routeId);
    if (decl.title.trim() === "") {
      throw new ManifestValidationError(id, `route "${routeId}" must have a non-empty title.`);
    }
  }

  const commands = manifest.commands ?? [];
  if (commands.length > 0 && !manifest.capabilities.includes("commands")) {
    throw new ManifestValidationError(id, 'plugins declaring commands must include the "commands" capability.');
  }

  const seenCommandIds = new Set<string>();
  for (const decl of commands) {
    const commandId = decl.id.trim();
    if (commandId === "" || commandId !== decl.id) {
      throw new ManifestValidationError(id, "commands entries must have a non-empty trimmed id.");
    }
    if (seenCommandIds.has(commandId)) {
      throw new ManifestValidationError(id, `duplicate command id "${commandId}".`);
    }
    seenCommandIds.add(commandId);
    if (decl.title.trim() === "") {
      throw new ManifestValidationError(id, `command "${commandId}" must have a non-empty title.`);
    }
  }

  const seenDeps = new Set<string>();
  for (const dep of manifest.dependsOn ?? []) {
    if (dep === id) {
      throw new ManifestValidationError(id, "plugin cannot depend on itself.");
    }
    if (dep.trim() === "" || dep !== dep.trim()) {
      throw new ManifestValidationError(id, `dependency id "${dep}" must be non-empty and trimmed.`);
    }
    if (seenDeps.has(dep)) {
      throw new ManifestValidationError(id, `duplicate dependency "${dep}".`);
    }
    seenDeps.add(dep);
  }

  const seenActivationEvents = new Set<string>();
  for (const ev of manifest.activationEvents ?? []) {
    const rawEvent: string = ev;
    const trimmed = rawEvent.trim();
    if (trimmed === "" || trimmed !== rawEvent) {
      throw new ManifestValidationError(id, `activationEvents entry "${rawEvent}" must be non-empty and trimmed.`);
    }
    if (!isValidActivationEvent(rawEvent)) {
      throw new ManifestValidationError(id, `activationEvents entry "${rawEvent}" does not match an allowed activation event pattern.`);
    }
    if (seenActivationEvents.has(rawEvent)) {
      throw new ManifestValidationError(id, `duplicate activationEvent "${rawEvent}".`);
    }
    seenActivationEvents.add(rawEvent);
  }
}
