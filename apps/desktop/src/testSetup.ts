import "@testing-library/jest-dom/vitest";
import { configure } from "@testing-library/dom";
import { afterEach } from "vitest";

// Lazy routes load their modules during a test, which can take over the default second on a busy two-core machine.
// Stays below `testTimeout` in vitest.config.ts so a miss still reports the query and the DOM.
configure({ asyncUtilTimeout: 5_000 });

// jsdom does not implement window.matchMedia; provide a deterministic mock for theme tests.
if (typeof window !== "undefined" && typeof window.matchMedia !== "function") {
  Object.defineProperty(window, "matchMedia", {
    writable: true,
    value: (query: string): MediaQueryList => ({
      matches: query.includes("dark"),
      media: query,
      onchange: null,
      addListener: () => undefined,
      removeListener: () => undefined,
      addEventListener: () => undefined,
      removeEventListener: () => undefined,
      dispatchEvent: () => false,
    }),
  });
}

// jsdom omits ResizeObserver used by SplitPane and virtualized containers.
if (typeof globalThis.ResizeObserver === "undefined") {
  globalThis.ResizeObserver = class ResizeObserver {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  };
}

// jsdom omits PointerEvent capture helpers used during SplitPane sash dragging.
if (typeof Element !== "undefined" && typeof Element.prototype.setPointerCapture !== "function") {
  Element.prototype.setPointerCapture = () => undefined;
  Element.prototype.releasePointerCapture = () => undefined;
}

// The appearance someone picks is kept on the device; each test starts without one.
afterEach(() => {
  try {
    localStorage.removeItem("opensecond:appearance");
  } catch {
    // No storage in this environment.
  }
});
