import { createServiceToken } from "./lifecycle";

/**
 * Framework-neutral renderer callback for a single structured message block.
 * Implementations receive the raw block payload and a host-supplied render context
 * and return host-defined output (for example, a UI element or view descriptor).
 */
export type MessageBlockRenderer<TContext = unknown, TOutput = unknown> = (block: unknown, context: TContext) => TOutput;

/** Registry mapping message block `kind` strings to pluggable, plugin-owned renderers. */
export interface MessageBlockRegistry {
  register<TContext = unknown, TOutput = unknown>(
    kind: string,
    renderer: MessageBlockRenderer<TContext, TOutput>,
    ownerPluginId?: string,
  ): () => void;
  resolve<TContext = unknown, TOutput = unknown>(kind: string): MessageBlockRenderer<TContext, TOutput> | undefined;
  has(kind: string): boolean;
  listKinds(): readonly string[];
  unregisterByPlugin(pluginId: string): number;
  clear(): void;
}

interface StoredMessageBlockRenderer {
  readonly renderer: MessageBlockRenderer;
  readonly ownerPluginId?: string;
}

/** Well-known host service token exposing the pluggable message block renderer registry. */
export const HOST_MESSAGE_BLOCKS_TOKEN = createServiceToken<MessageBlockRegistry>("host.message_blocks");

/** Creates a fresh, framework-neutral [`MessageBlockRegistry`] instance. */
export function createMessageBlockRegistry(): MessageBlockRegistry {
  const entries = new Map<string, StoredMessageBlockRenderer>();

  const register = <TContext = unknown, TOutput = unknown>(
    kind: string,
    renderer: MessageBlockRenderer<TContext, TOutput>,
    ownerPluginId?: string,
  ): (() => void) => {
    const trimmedKind = kind.trim();
    if (trimmedKind === "" || trimmedKind !== kind) {
      throw new Error(`Invalid message block kind "${kind}": must be non-empty and trimmed.`);
    }
    const entry: StoredMessageBlockRenderer = {
      renderer: renderer as MessageBlockRenderer,
      ...(ownerPluginId !== undefined ? { ownerPluginId } : {}),
    };
    entries.set(trimmedKind, entry);

    let disposed = false;
    return (): void => {
      if (disposed) return;
      disposed = true;
      if (entries.get(trimmedKind) === entry) {
        entries.delete(trimmedKind);
      }
    };
  };

  const resolve = <TContext = unknown, TOutput = unknown>(kind: string): MessageBlockRenderer<TContext, TOutput> | undefined => {
    const entry = entries.get(kind);
    return entry ? (entry.renderer as MessageBlockRenderer<TContext, TOutput>) : undefined;
  };

  const has = (kind: string): boolean => entries.has(kind);

  const listKinds = (): readonly string[] => Array.from(entries.keys());

  const unregisterByPlugin = (pluginId: string): number => {
    let removed = 0;
    for (const [kind, entry] of entries) {
      if (entry.ownerPluginId === pluginId) {
        entries.delete(kind);
        removed += 1;
      }
    }
    return removed;
  };

  const clear = (): void => {
    entries.clear();
  };

  return {
    register,
    resolve,
    has,
    listKinds,
    unregisterByPlugin,
    clear,
  };
}
