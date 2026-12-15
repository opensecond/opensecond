import { Script, runInNewContext } from "node:vm";
import { describe, expect, it } from "vitest";
import {
  CLOSING_BINDING,
  ELEMENT_CHECK,
  FOCUS_CHECK,
  GUARD,
  PILL,
  PILL_BINDING,
  SECRET_MEMORY,
  UNPILL,
  island,
  pointAt,
} from "./page-scripts";

/** Runs a page script's text against a stand-in document whose focus is `focus`, remembering `was` as secret. */
function focusOf(focus: unknown, was: WeakSet<object> | undefined = undefined): unknown {
  return runInNewContext(FOCUS_CHECK, { document: { activeElement: focus }, __opensecondWasSecret: was });
}

const input = (type: string, autocomplete = "") => ({ tagName: "INPUT", type, getAttribute: () => autocomplete });

/** SECRET_MEMORY run over a stand-in document holding `fields`: its memory, and its watcher's callback. */
function memoryOver(fields: object[]): { was: WeakSet<object>; changed: (records: object[]) => void } {
  let changed: (records: object[]) => void = () => undefined;
  class Watcher {
    constructor(callback: (records: object[]) => void) {
      changed = callback;
    }
    observe(): void {}
  }
  const root = { nodeType: 1, tagName: "HTML", getAttribute: () => null, querySelectorAll: () => fields };
  const sandbox: Record<string, unknown> = { document: { documentElement: root }, MutationObserver: Watcher, WeakSet };
  runInNewContext(SECRET_MEMORY, sandbox);
  return { was: sandbox.__opensecondWasSecret as WeakSet<object>, changed };
}

describe("the page scripts", () => {
  it("are scripts a page can run", () => {
    for (const script of [PILL, UNPILL, GUARD, FOCUS_CHECK, pointAt(1, 2, "mousePressed"), island("drive", 'it\'s "quoted"')]) {
      expect(() => new Script(script)).not.toThrow();
    }
    expect(() => new Script(`(${ELEMENT_CHECK})`)).not.toThrow();
    expect(PILL).toContain(`${PILL_BINDING}(ui.box.classList.contains("turn") ? "handback" : "pause")`);
    expect(PILL).toContain("OpenSecond is driving");
    expect(PILL).toContain("Your turn");
    expect(PILL).toContain('mode: "closed"');
    expect(PILL).toContain('setAttribute("aria-hidden", "true")');
    expect(GUARD).toContain(CLOSING_BINDING);
    // The page's CSS can't hide or move the island (top centre), and letting go stops what keeps it up.
    expect(PILL).toContain("display:block !important");
    expect(PILL).toContain("top:10px !important");
    expect(PILL).toContain(":host{all:initial}");
    expect(PILL).not.toContain("#2563eb");
    expect(PILL).toContain("setInterval(draw, 1000)");
    expect(UNPILL).toContain("__opensecondStop?.()");
  });

  it("tells the island what to say, before or after its script comes", () => {
    const painted: unknown[] = [];
    const early: Record<string, unknown> = {};
    runInNewContext(island("turn", "Pick a seat on NL 758"), early);
    expect(early.__opensecondIslandState).toEqual(["turn", "Pick a seat on NL 758"]);
    const later: Record<string, unknown> = { __opensecondIsland: () => painted.push(later.__opensecondIslandState) };
    runInNewContext(island("drive", "x".repeat(300)), later);
    expect(painted).toEqual([["drive", "x".repeat(120)]]);
  });

  it("finds a password or code field with the focus", () => {
    expect(focusOf(input("password"))).toBe("secret");
    expect(focusOf(input("text", "one-time-code"))).toBe("secret");
    expect(focusOf(input("text", "username current-password"))).toBe("secret");
    expect(focusOf(input("email", "email"))).toBe("plain");
    expect(focusOf(null)).toBe("plain");
  });

  it("looks into open shadow roots and same-site frames, and can't into another site's", () => {
    const host = { tagName: "MY-FIELD", shadowRoot: { activeElement: input("password") } };
    expect(focusOf(host)).toBe("secret");
    const frame = { tagName: "IFRAME", contentDocument: { activeElement: input("password") } };
    expect(focusOf(frame)).toBe("secret");
    expect(focusOf({ tagName: "IFRAME", contentDocument: null })).toBe("unknown");
  });

  it("remembers a field that was a password field after its type changes", () => {
    const field = input("password");
    const plain = input("text");
    const { was, changed } = memoryOver([field, plain]);
    expect(was.has(field)).toBe(true);
    expect(was.has(plain)).toBe(false);
    field.type = "text";
    expect(focusOf(field)).toBe("plain");
    expect(focusOf(field, was)).toBe("secret");
    // A field turned from password to text after OpenSecond came: its old type is remembered.
    const later = input("text");
    changed([{ type: "attributes", attributeName: "type", oldValue: "password", target: later }]);
    expect(focusOf(later, was)).toBe("secret");
    const check = runInNewContext(`(${ELEMENT_CHECK})`, { __opensecondWasSecret: was }) as (this: unknown) => boolean;
    expect(check.call(later)).toBe(true);
    // A password field added later is remembered too.
    const added = { ...input("password"), nodeType: 1, querySelectorAll: () => [] };
    changed([{ type: "childList", addedNodes: [added] }]);
    expect(was.has(added)).toBe(true);
  });

  it("checks the element a fill is called on", () => {
    const check = runInNewContext(`(${ELEMENT_CHECK})`) as (this: unknown) => boolean;
    expect(check.call(input("password"))).toBe(true);
    expect(check.call(input("text"))).toBe(false);
  });
});
