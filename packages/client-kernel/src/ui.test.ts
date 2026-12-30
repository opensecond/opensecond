import { describe, expect, it, vi } from "vitest";
import {
  MAX_EXTENSION_VIEW_DEPTH,
  validateExtensionViewDocument,
  type DeclarativeViewProvider,
  type ExtensionViewActionEvent,
  type ExtensionViewDocument,
  type ExtensionViewNode,
} from "./ui";

function buildNestedSections(depth: number): ExtensionViewNode {
  let node: ExtensionViewNode = {
    kind: "metric_row",
    id: "leaf",
    label: "Depth leaf",
    value: String(depth),
    tone: "neutral",
  };
  for (let current = depth - 1; current >= 1; current -= 1) {
    node = {
      kind: "section",
      id: `section-${current}`,
      title: `Section ${current}`,
      children: [node],
    };
  }
  return node;
}

describe("validateExtensionViewDocument", () => {
  it("accepts a valid document containing all 8 node kinds and preserves JSON serializability", () => {
    const doc: ExtensionViewDocument = {
      id: "ext-focus-summary",
      title: "Focus",
      emptyText: "Nothing scheduled.",
      nodes: [
        {
          kind: "section",
          id: "overview",
          title: "Overview",
          subtitle: "Current session",
          badge: "Active",
          collapsible: true,
          defaultExpanded: true,
          action: { id: "refresh", label: "Refresh", variant: "ghost", loading: false },
          children: [
            {
              kind: "kpi_grid",
              id: "kpis",
              items: [
                { id: "streak", label: "Streak", value: "5d", detail: "+1 today", tone: "success" },
                { label: "Minutes", value: "120", tone: "neutral" },
              ],
            },
            {
              kind: "metric_row",
              id: "load",
              label: "Remaining",
              value: "25m",
              detail: "Deep work",
              tone: "warn",
            },
            {
              kind: "toggle_row",
              id: "dnd",
              label: "Mute alerts",
              description: "Pause notifications while active",
              checked: true,
              disabled: false,
              actionId: "toggle_dnd",
            },
            {
              kind: "list_row",
              id: "next-task",
              title: "Ship kernel schema",
              subtitle: "Wave 1A",
              badge: "P1",
              tone: "danger",
              icon: "bolt",
              actionId: "open_task",
            },
            {
              kind: "action_row",
              id: "controls",
              actions: [
                { id: "start", label: "Start", variant: "primary" },
                { id: "pause", label: "Pause", variant: "secondary", disabled: true },
              ],
            },
            {
              kind: "notice",
              id: "sync-warning",
              tone: "warn",
              title: "Offline mode",
              body: "Changes will sync once reconnected.",
              action: { id: "retry", label: "Retry", variant: "primary" },
            },
            {
              kind: "field",
              id: "session-name",
              label: "Session label",
              fieldKind: "text",
              value: "Writing",
              placeholder: "Describe focus block",
              actionId: "set_label",
            },
            {
              kind: "field",
              id: "session-minutes",
              label: "Duration (min)",
              fieldKind: "number",
              value: 25,
              actionId: "set_minutes",
            },
            {
              kind: "field",
              id: "session-mode",
              label: "Mode",
              fieldKind: "select",
              value: "strict",
              options: [
                { value: "strict", label: "Strict" },
                { value: "flexible", label: "Flexible" },
              ],
              actionId: "set_mode",
            },
          ],
        },
      ],
    };

    expect(() => validateExtensionViewDocument(doc)).not.toThrow();
    const roundTripped = JSON.parse(JSON.stringify(doc)) as ExtensionViewDocument;
    expect(roundTripped).toEqual(doc);
    expect(() => validateExtensionViewDocument(roundTripped)).not.toThrow();
  });

  it("accepts an empty nodes array with emptyText", () => {
    expect(() =>
      validateExtensionViewDocument({
        id: "empty-view",
        nodes: [],
        emptyText: "No data available.",
      }),
    ).not.toThrow();
  });

  it("rejects empty or whitespace document ids and unknown node kinds", () => {
    expect(() => validateExtensionViewDocument({ id: "", nodes: [] })).toThrow(/id/i);
    expect(() => validateExtensionViewDocument({ id: "   ", nodes: [] })).toThrow(/id/i);

    const unknownNode = { kind: "chart", id: "c1" } as unknown as ExtensionViewNode;
    expect(() => validateExtensionViewDocument({ id: "bad-kind", nodes: [unknownNode] })).toThrow(/unknown node kind "chart"/i);
  });

  it("rejects empty ids and actionIds on toggle_row, list_row, and field", () => {
    expect(() =>
      validateExtensionViewDocument({
        id: "bad-toggle",
        nodes: [{ kind: "toggle_row", id: " ", label: "Toggle", checked: false, actionId: "a" }],
      }),
    ).toThrow(/toggle_row.*id/i);
    expect(() =>
      validateExtensionViewDocument({
        id: "bad-toggle-action",
        nodes: [{ kind: "toggle_row", id: "t1", label: "Toggle", checked: false, actionId: " " }],
      }),
    ).toThrow(/actionId/i);
    expect(() =>
      validateExtensionViewDocument({
        id: "bad-list",
        nodes: [{ kind: "list_row", id: "", title: "Item" }],
      }),
    ).toThrow(/list_row.*id/i);
    expect(() =>
      validateExtensionViewDocument({
        id: "bad-list-action",
        nodes: [{ kind: "list_row", id: "row-1", title: "Item", actionId: "  " }],
      }),
    ).toThrow(/actionId/i);
    expect(() =>
      validateExtensionViewDocument({
        id: "bad-field-id",
        nodes: [{ kind: "field", id: "", label: "Name", fieldKind: "text", value: "", actionId: "set" }],
      }),
    ).toThrow(/field.*id/i);
    expect(() =>
      validateExtensionViewDocument({
        id: "bad-field-action",
        nodes: [{ kind: "field", id: "f1", label: "Name", fieldKind: "text", value: "", actionId: "" }],
      }),
    ).toThrow(/actionId/i);
  });

  it("rejects select fields with missing or empty options", () => {
    expect(() =>
      validateExtensionViewDocument({
        id: "missing-options",
        nodes: [{ kind: "field", id: "mode", label: "Mode", fieldKind: "select", value: "a", actionId: "set_mode" }],
      }),
    ).toThrow(/option/i);
    expect(() =>
      validateExtensionViewDocument({
        id: "empty-options",
        nodes: [{ kind: "field", id: "mode", label: "Mode", fieldKind: "select", value: "a", options: [], actionId: "set_mode" }],
      }),
    ).toThrow(/option/i);
    expect(() =>
      validateExtensionViewDocument({
        id: "malformed-option",
        nodes: [
          {
            kind: "field",
            id: "mode",
            label: "Mode",
            fieldKind: "select",
            value: "a",
            options: [null as unknown as { value: string; label: string }],
            actionId: "set_mode",
          },
        ],
      }),
    ).toThrow(/option must be an object/i);
    expect(() =>
      validateExtensionViewDocument({
        id: "object-title",
        title: { nested: true } as unknown as string,
        nodes: [],
      }),
    ).toThrow(/title must be a string/i);
  });

  it("rejects empty action ids or labels across action_row, section, and notice", () => {
    expect(() =>
      validateExtensionViewDocument({
        id: "bad-action-row-id",
        nodes: [{ kind: "action_row", actions: [{ id: "", label: "Go" }] }],
      }),
    ).toThrow(/action.*id/i);
    expect(() =>
      validateExtensionViewDocument({
        id: "bad-action-row-label",
        nodes: [{ kind: "action_row", actions: [{ id: "go", label: "   " }] }],
      }),
    ).toThrow(/label/i);
    expect(() =>
      validateExtensionViewDocument({
        id: "bad-section-action",
        nodes: [{ kind: "section", title: "S", action: { id: " ", label: "Run" }, children: [] }],
      }),
    ).toThrow(/action.*id/i);
    expect(() =>
      validateExtensionViewDocument({
        id: "bad-notice-action",
        nodes: [{ kind: "notice", tone: "neutral", title: "Info", action: { id: "ok", label: "" } }],
      }),
    ).toThrow(/label/i);
  });

  it("rejects invalid tones on notice", () => {
    const invalidTone = "info" as unknown as ExtensionViewDocument["nodes"][number] & { kind: "notice" };
    expect(() =>
      validateExtensionViewDocument({
        id: "bad-tone",
        nodes: [{ ...invalidTone, kind: "notice", title: "Heads up" }],
      }),
    ).toThrow(/tone/i);
  });

  it("allows nesting up to MAX_EXTENSION_VIEW_DEPTH (16) and rejects depth 17", () => {
    expect(MAX_EXTENSION_VIEW_DEPTH).toBe(16);
    expect(() => validateExtensionViewDocument({ id: "depth-16", nodes: [buildNestedSections(16)] })).not.toThrow();
    expect(() => validateExtensionViewDocument({ id: "depth-17", nodes: [buildNestedSections(17)] })).toThrow(/depth 17/i);
  });
});

describe("DeclarativeViewProvider contract", () => {
  it("supports subscription updates, validated document reads, and action dispatch", async () => {
    let enabled = false;
    let label = "Default";
    const listeners = new Set<() => void>();
    const received: ExtensionViewActionEvent[] = [];

    const notify = (): void => {
      for (const listener of listeners) {
        listener();
      }
    };

    const provider: DeclarativeViewProvider = {
      subscribe(listener) {
        listeners.add(listener);
        return () => {
          listeners.delete(listener);
        };
      },
      getDocument() {
        return {
          id: "sample-provider",
          nodes: [
            { kind: "toggle_row", id: "enabled", label: "Enabled", checked: enabled, actionId: "set_enabled" },
            { kind: "field", id: "label", label: "Label", fieldKind: "text", value: label, actionId: "set_label" },
            { kind: "action_row", actions: [{ id: "reset", label: "Reset", variant: "ghost" }] },
          ],
        };
      },
      onAction(event) {
        received.push(event);
        if (event.actionId === "set_enabled" && typeof event.value === "boolean") {
          enabled = event.value;
          notify();
        } else if (event.actionId === "set_label" && typeof event.value === "string") {
          label = event.value;
          notify();
        } else if (event.actionId === "reset") {
          enabled = false;
          label = "Default";
          notify();
        }
      },
    };

    const listener = vi.fn();
    const unsub = provider.subscribe(listener);
    validateExtensionViewDocument(provider.getDocument());

    await provider.onAction?.({ actionId: "set_enabled", value: true });
    await provider.onAction?.({ actionId: "set_label", value: "Custom" });
    await provider.onAction?.({ actionId: "reset", payload: { reason: "user" } });

    expect(listener).toHaveBeenCalledTimes(3);
    expect(received).toEqual([
      { actionId: "set_enabled", value: true },
      { actionId: "set_label", value: "Custom" },
      { actionId: "reset", payload: { reason: "user" } },
    ]);

    unsub();
    await provider.onAction?.({ actionId: "set_enabled", value: true });
    expect(listener).toHaveBeenCalledTimes(3);
    validateExtensionViewDocument(provider.getDocument());
  });
});
