import type { ClientKernel } from "@opensecond/client-kernel";

type DesktopKernelMessageBlockResolver = (kind: string) => ((block: unknown, ctx: unknown) => unknown) | undefined;

let activeKernel: ClientKernel | null = null;
let unsubscribeActiveKernel: (() => void) | null = null;
let activeMessageBlockResolver: DesktopKernelMessageBlockResolver | null = null;
let version = 0;
const listeners = new Set<() => void>();
const boundStores = new WeakMap<object, number>();

function notify(): void {
  version += 1;
  for (const listener of [...listeners]) {
    listener();
  }
}

/** Forces a reactive kernel version bump so mounted slots re-read state after async activation. */
export function notifyDesktopKernelChange(): void {
  notify();
}

/** Returns the active Desktop `ClientKernel` once `desktop-kernel-lazy` has booted, or `null` before boot. */
export function getDesktopKernel(): ClientKernel | null {
  return activeKernel;
}

/** Replaces the active Desktop `ClientKernel`, wiring subscription forwarding to its reactive version updates. */
export function setDesktopKernel(kernel: ClientKernel | null): void {
  if (kernel === activeKernel) return;
  unsubscribeActiveKernel?.();
  unsubscribeActiveKernel = null;
  activeKernel = kernel;
  if (kernel !== null) {
    unsubscribeActiveKernel = kernel.subscribe(() => {
      notify();
    });
  } else {
    activeMessageBlockResolver = null;
  }
  notify();
}

/** Binds the active Desktop kernel's message block resolver without pulling `@opensecond/client-kernel` into Entry JS. */
export function setDesktopMessageBlockResolver(resolver: DesktopKernelMessageBlockResolver | null): void {
  activeMessageBlockResolver = resolver;
}

/** Resolves a message block renderer registered via `HOST_MESSAGE_BLOCKS_TOKEN` on the active Desktop kernel. */
export function resolveDesktopKernelMessageBlockRenderer(kind: string): ((block: unknown, ctx: unknown) => unknown) | undefined {
  return activeMessageBlockResolver?.(kind);
}

/** Subscribes to both active kernel ref swaps and mutations inside the active kernel. */
export function subscribeDesktopKernel(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Monotonic version counter incremented on kernel ref swaps and active kernel updates (for `useSyncExternalStore`). */
export function getDesktopKernelVersion(): number {
  return version;
}

/** Marks a workspace store as actively bound to `bindDesktopKernelLifecycle` so extensions avoid duplicate live refreshes. */
export function markDesktopKernelBoundStore(store: object): () => void {
  boundStores.set(store, (boundStores.get(store) ?? 0) + 1);
  let cleaned = false;
  return () => {
    if (cleaned) return;
    cleaned = true;
    const next = (boundStores.get(store) ?? 0) - 1;
    if (next <= 0) {
      boundStores.delete(store);
    } else {
      boundStores.set(store, next);
    }
  };
}

/** Returns `true` when `store` currently has an active `bindDesktopKernelLifecycle` subscription forwarding live events. */
export function isDesktopKernelBoundToStore(store: object): boolean {
  return (boundStores.get(store) ?? 0) > 0;
}
