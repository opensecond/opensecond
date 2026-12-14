import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import {
  Button,
  Checkbox,
  ContextMenu,
  Dialog,
  Drawer,
  DropdownMenu,
  LivingEmberMark,
  Markdown,
  Popover,
  SegmentedControl,
  Select,
  Switch,
  Tab,
  TabList,
  TabPanel,
  Tabs,
  ThemeProvider,
  ToastProvider,
  Tooltip,
  useToast,
} from "../index.ts";

function withProviders(ui: React.ReactNode) {
  return (
    <ThemeProvider initialAppearance="dark" initialPreset="paper">
      <ToastProvider>{ui}</ToastProvider>
    </ThemeProvider>
  );
}

describe("Design System primitives", () => {
  it("renders Button variants and busy state", () => {
    const onClick = vi.fn();
    render(
      withProviders(
        <>
          <Button variant="primary" shortcut="⌘K" onClick={onClick}>
            Save
          </Button>
          <Button variant="secondary" loading>
            Loading
          </Button>
        </>,
      ),
    );
    const saveBtn = screen.getByRole("button", { name: /Save/i });
    fireEvent.click(saveBtn);
    expect(onClick).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: /Loading/i })).toHaveAttribute("aria-busy", "true");
  });

  it("supports roving arrow-key navigation in SegmentedControl and Tabs", async () => {
    const user = userEvent.setup();
    function Harness() {
      const [mode, setMode] = useState("light");
      const [tab, setTab] = useState("one");
      return (
        <>
          <SegmentedControl
            aria-label="Appearance"
            value={mode}
            onChange={setMode}
            options={[
              { value: "light", label: "Light" },
              { value: "dark", label: "Dark" },
            ]}
          />
          <Tabs value={tab} onValueChange={setTab}>
            <TabList aria-label="Demo tabs">
              <Tab value="one">Tab One</Tab>
              <Tab value="two">Tab Two</Tab>
            </TabList>
            <TabPanel value="one">Panel One</TabPanel>
            <TabPanel value="two">Panel Two</TabPanel>
          </Tabs>
        </>
      );
    }

    render(withProviders(<Harness />));
    const lightRadio = screen.getByRole("radio", { name: "Light" });
    lightRadio.focus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("radio", { name: "Dark" })).toHaveAttribute("aria-checked", "true");

    const tabOne = screen.getByRole("tab", { name: "Tab One" });
    tabOne.focus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByText("Panel Two")).toBeInTheDocument();
  });

  it("toggles Switch, Checkbox (including indeterminate), and keyboard Select", async () => {
    const user = userEvent.setup();
    function Controls() {
      const [enabled, setEnabled] = useState(false);
      const [checked, setChecked] = useState<boolean | "indeterminate">("indeterminate");
      const [target, setTarget] = useState("hut");
      return (
        <>
          <Switch checked={enabled} onCheckedChange={setEnabled} label="Keep lit" />
          <Checkbox checked={checked} onCheckedChange={(v) => setChecked(v)} label="Select all" />
          <Select
            label="Target"
            value={target}
            onChange={setTarget}
            options={[
              { value: "hut", label: "Local Hut" },
              { value: "server", label: "Remote Server" },
            ]}
          />
        </>
      );
    }

    render(withProviders(<Controls />));
    const sw = screen.getByRole("switch", { name: "Keep lit" });
    expect(sw).toHaveAttribute("aria-checked", "false");
    await user.click(sw);
    expect(sw).toHaveAttribute("aria-checked", "true");

    const cb = screen.getByRole("checkbox", { name: "Select all" });
    expect(cb).toHaveAttribute("aria-checked", "mixed");
    await user.click(cb);
    expect(cb).toHaveAttribute("aria-checked", "true");

    const combo = screen.getByRole("combobox", { name: "Target" });
    await user.click(combo);
    await user.click(screen.getByRole("option", { name: "Remote Server" }));
    expect(combo).toHaveTextContent("Remote Server");
  });

  it("puts Popover's triggerClassName on the trigger's wrapper, keeping the inline default without it", () => {
    render(
      withProviders(
        <>
          <Popover
            trigger={(aria) => (
              <button type="button" {...aria}>
                Wide trigger
              </button>
            )}
            triggerClassName="flex w-full min-w-0"
          >
            <div>Wide content</div>
          </Popover>
          <Popover
            trigger={(aria) => (
              <button type="button" {...aria}>
                Plain trigger
              </button>
            )}
          >
            <div>Plain content</div>
          </Popover>
        </>,
      ),
    );
    const wide = screen.getByRole("button", { name: "Wide trigger" }).parentElement!;
    expect(wide).toHaveClass("relative", "flex", "w-full", "min-w-0");
    expect(wide).not.toHaveClass("inline-flex");
    const plain = screen.getByRole("button", { name: "Plain trigger" }).parentElement!;
    expect(plain.className).toBe("relative inline-flex");
  });

  it("dismisses Dialog and Popover on Escape and renders DropdownMenu + Toast", async () => {
    const user = userEvent.setup();
    function OverlayDemo() {
      const [open, setOpen] = useState(false);
      const { pushToast } = useToast();
      return (
        <>
          <Button onClick={() => setOpen(true)}>Launch Modal</Button>
          <Dialog open={open} onOpenChange={setOpen} title="Test Modal">
            <p>Inside modal</p>
          </Dialog>
          <Popover
            trigger={({ toggle, ...aria }) => (
              <Button onClick={toggle} {...aria}>
                Pop Trigger
              </Button>
            )}
          >
            <div>Popover content</div>
          </Popover>
          <DropdownMenu
            items={[{ id: "toast", label: "Notify", onSelect: () => pushToast({ title: "Saved cleanly", tone: "success" }) }]}
            trigger={({ toggle, ...aria }) => (
              <Button onClick={toggle} {...aria}>
                Actions
              </Button>
            )}
          />
        </>
      );
    }

    render(withProviders(<OverlayDemo />));
    await user.click(screen.getByRole("button", { name: "Launch Modal" }));
    expect(screen.getByRole("dialog", { name: "Test Modal" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Test Modal" })).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Pop Trigger" }));
    expect(screen.getByText("Popover content")).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.queryByText("Popover content")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Actions" }));
    await user.click(screen.getByRole("menuitem", { name: "Notify" }));
    expect(screen.getByText("Saved cleanly")).toBeInTheDocument();
  });

  it("renders AST Markdown safely without raw HTML execution and supports CodeBlock copy", async () => {
    const user = userEvent.setup();
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });

    const md = `Hello **OpenSecond** [safe](https://opensecond.ai) [blocked](javascript:alert(1))

<script>window.__xss = true</script>

\`\`\`ts
const port = 18990;
\`\`\``;

    render(withProviders(<Markdown source={md} />));
    expect(screen.getByRole("link", { name: "safe" })).toHaveAttribute("href", "https://opensecond.ai");
    expect(screen.queryByRole("link", { name: "blocked" })).not.toBeInTheDocument();
    expect((window as unknown as { __xss?: boolean }).__xss).toBeUndefined();

    await user.click(screen.getByRole("button", { name: "Copy code" }));
    expect(writeText).toHaveBeenCalledWith("const port = 18990;");
  });

  it("links inline task references only when taskRefs is enabled and skips code, URLs, and word-joined tokens", () => {
    const key = (id: number) => `${"T-"}${id}`;
    const legacyKey = (id: number) => `${"OT-"}${id}`;
    const k1 = key(42);
    const k2 = key(77);
    const k3 = legacyKey(108);
    const k4 = key(19);
    const k5 = key(23);
    const k6 = key(31);
    const kCode = key(1);
    const kPath = key(2);
    const kExisting = key(3);
    const kSuffix = key(4);
    const kZero = key(0);
    const kFence = key(5);

    const md = [
      `See ${k1}, **${k2}**, *${k3}* in prose.`,
      `> Blockquote ${k4}`,
      `- List item ${k5}`,
      `| Task | Notes |\n| --- | --- |\n| ${k6} | Ready |`,
      `Ignore \`${kCode}\`, feat/${kPath}, NOT-${"11"}, [${kExisting}](https://example.com), ${kSuffix}x, ${kZero}.`,
      "```ts\nconst ref = '" + kFence + "';\n```",
    ].join("\n\n");

    const { rerender } = render(withProviders(<Markdown source={md} />));
    expect(screen.queryByTestId("task-ref-42")).not.toBeInTheDocument();

    const onOpenLink = vi.fn();
    rerender(
      withProviders(
        <Markdown source={md} taskRefs onOpenLink={onOpenLink} resolveTaskTitle={(id) => (id === 42 ? "Fix chat folding" : undefined)} />,
      ),
    );

    const link42 = screen.getByTestId("task-ref-42");
    expect(link42).toHaveTextContent(k1);
    expect(link42).toHaveAttribute("href", "opensecond://task/42");
    expect(link42).toHaveAttribute("title", "Fix chat folding");

    expect(screen.getByTestId("task-ref-77")).toHaveTextContent(k2);
    expect(screen.getByTestId("task-ref-108")).toHaveTextContent(k3);
    expect(screen.getByTestId("task-ref-19")).toHaveTextContent(k4);
    expect(screen.getByTestId("task-ref-23")).toHaveTextContent(k5);
    expect(screen.getByTestId("task-ref-31")).toHaveTextContent(k6);
    expect(screen.getByTestId("task-ref-31")).not.toHaveAttribute("title");

    expect(screen.queryByTestId("task-ref-1")).not.toBeInTheDocument();
    expect(screen.queryByTestId("task-ref-2")).not.toBeInTheDocument();
    expect(screen.queryByTestId("task-ref-3")).not.toBeInTheDocument();
    expect(screen.queryByTestId("task-ref-4")).not.toBeInTheDocument();
    expect(screen.queryByTestId("task-ref-5")).not.toBeInTheDocument();
    expect(screen.queryByTestId("task-ref-0")).not.toBeInTheDocument();
    expect(screen.queryByTestId("task-ref-11")).not.toBeInTheDocument();

    fireEvent.click(link42);
    fireEvent.click(screen.getByTestId("task-ref-108"));
    expect(onOpenLink).toHaveBeenNthCalledWith(1, "opensecond://task/42");
    expect(onOpenLink).toHaveBeenNthCalledWith(2, "opensecond://task/108");
  });

  it("renders LivingEmberMark states cleanly", () => {
    const { rerender } = render(withProviders(<LivingEmberMark size={32} tint="amber" state="working" alt="Ember" />));
    const img = screen.getByRole("img", { name: "Ember" });
    expect(img).toHaveAttribute("data-ember-tint", "amber");
    expect(img).toHaveAttribute("data-ember-state", "working");

    rerender(withProviders(<LivingEmberMark size={32} tint="blue" state="offDuty" alt="Ember" />));
    expect(img).toHaveAttribute("data-ember-state", "offDuty");
  });

  it("draws LivingEmberMark as the official 5:3:7 eclipse in the theme's text colour", () => {
    render(withProviders(<LivingEmberMark size={16} state="idle" alt="OpenSecond eclipse" />));
    const svg = screen.getByRole("img", { name: "OpenSecond eclipse" }).querySelector("svg")!;
    expect(svg).toHaveAttribute("viewBox", "-54 -54 108 108");
    expect(svg).toHaveAttribute("fill", "currentColor");
    const disc = svg.querySelector("circle");
    expect(disc).toHaveAttribute("cx", "-14");
    expect(disc).toHaveAttribute("r", "35");
    expect(svg.querySelector("path")).toHaveAttribute("d", "M14 -35A35 35 0 0 1 14 35A44.82187 44.82187 0 0 0 14 -35Z");
    // Small marks hold still so their edges stay sharp; working marks still breathe.
    expect(svg.getAttribute("class")).not.toContain("eh-ember-body-idle");
  });

  it("portals DropdownMenu outside overflow-hidden containers, selects cleanly on pointerdown+click, and restores focus on Escape", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    const onAncestorKeyDown = vi.fn();

    render(
      withProviders(
        <div data-testid="clipped-container" className="overflow-hidden" onKeyDown={onAncestorKeyDown}>
          <DropdownMenu
            aria-label="Portal menu"
            items={[
              { id: "first", label: "First Action", shortcut: "⌘1", onSelect },
              { id: "second", label: "Second Action", shortcut: "⌘2", onSelect: vi.fn() },
            ]}
            trigger={({ toggle, ...aria }) => (
              <Button onClick={toggle} {...aria}>
                Open Menu
              </Button>
            )}
          />
        </div>,
      ),
    );

    const clipped = screen.getByTestId("clipped-container");
    const trigger = screen.getByRole("button", { name: "Open Menu" });
    await user.click(trigger);

    const menu = screen.getByRole("menu", { name: "Portal menu" });
    expect(document.body.contains(menu)).toBe(true);
    expect(clipped.contains(menu)).toBe(false);

    // Arrow key navigation inside portaled menu must not bubble into ancestor keyboard handlers.
    await user.keyboard("{ArrowDown}");
    expect(onAncestorKeyDown).not.toHaveBeenCalled();

    // Pointer down inside the portaled menu must NOT dismiss before click/onSelect runs.
    const firstItem = screen.getByRole("menuitem", { name: /First Action/i });
    fireEvent.pointerDown(firstItem);
    expect(screen.getByRole("menu", { name: "Portal menu" })).toBeInTheDocument();
    fireEvent.click(firstItem);
    expect(onSelect).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("menu", { name: "Portal menu" })).not.toBeInTheDocument();

    // Outside pointerdown closes the portaled menu.
    await user.click(trigger);
    expect(screen.getByRole("menu", { name: "Portal menu" })).toBeInTheDocument();
    fireEvent.pointerDown(document.body);
    expect(screen.queryByRole("menu", { name: "Portal menu" })).not.toBeInTheDocument();

    // Escape closes and restores focus to trigger.
    await user.click(trigger);
    expect(screen.getByRole("menu", { name: "Portal menu" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu", { name: "Portal menu" })).not.toBeInTheDocument();
    expect(document.activeElement).toBe(trigger);
  });

  it("portals Popover, Select, Tooltip, and ContextMenu into document.body with outside-click dismissal", async () => {
    const user = userEvent.setup();
    const onSelectChange = vi.fn();
    const onContextAction = vi.fn();
    const onPopoverInner = vi.fn();

    render(
      withProviders(
        <div data-testid="clipped-pane" className="overflow-hidden">
          <Popover
            trigger={({ toggle, ...aria }) => (
              <Button onClick={toggle} {...aria}>
                Popover Trigger
              </Button>
            )}
          >
            <button type="button" onClick={onPopoverInner}>
              Inner Action
            </button>
          </Popover>

          <Select
            label="Portal Select"
            value="a"
            onChange={onSelectChange}
            options={[
              { value: "a", label: "Alpha" },
              { value: "b", label: "Beta" },
            ]}
          />

          <Tooltip content="Helpful tip" shortcut="⌘T" delayMs={20}>
            <button type="button">Hover Target</button>
          </Tooltip>

          <ContextMenu aria-label="Row actions" items={[{ id: "copy", label: "Copy Row", onSelect: onContextAction }]}>
            <div data-testid="ctx-area">Right-click target</div>
          </ContextMenu>
        </div>,
      ),
    );

    const clipped = screen.getByTestId("clipped-pane");

    // Popover portals outside clipped pane, allows internal clicks, and dismisses on outside pointerdown.
    await user.click(screen.getByRole("button", { name: "Popover Trigger" }));
    const popDialog = screen.getByRole("dialog");
    expect(clipped.contains(popDialog)).toBe(false);
    const innerBtn = screen.getByRole("button", { name: "Inner Action" });
    fireEvent.pointerDown(innerBtn);
    fireEvent.click(innerBtn);
    expect(onPopoverInner).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    fireEvent.pointerDown(document.body);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

    // Select portals listbox, matches non-zero trigger width, and selects on click.
    const combo = screen.getByRole("combobox", { name: "Portal Select" });
    vi.spyOn(combo, "getBoundingClientRect").mockReturnValue({
      left: 48,
      top: 100,
      right: 268,
      bottom: 136,
      width: 220,
      height: 36,
      x: 48,
      y: 100,
      toJSON: () => ({}),
    });
    await user.click(combo);
    const listbox = screen.getByRole("listbox");
    expect(clipped.contains(listbox)).toBe(false);
    expect(listbox.style.width).toBe("220px");
    expect(listbox.style.left).toBe("48px");
    const betaOpt = screen.getByRole("option", { name: "Beta" });
    fireEvent.pointerDown(betaOpt);
    fireEvent.click(betaOpt);
    expect(onSelectChange).toHaveBeenCalledWith("b");
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();

    // Tooltip portals into document.body on mouseEnter/focus and hides on mouseLeave.
    vi.useFakeTimers();
    try {
      const hoverTarget = screen.getByRole("button", { name: "Hover Target" });
      fireEvent.mouseEnter(hoverTarget.parentElement!);
      act(() => {
        vi.advanceTimersByTime(30);
      });
      const tooltip = screen.getByRole("tooltip");
      expect(clipped.contains(tooltip)).toBe(false);
      expect(tooltip).toHaveTextContent("Helpful tip");
      fireEvent.mouseLeave(hoverTarget.parentElement!);
      expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }

    // ContextMenu portals to document.body and triggers item onSelect cleanly.
    fireEvent.contextMenu(screen.getByTestId("ctx-area"), { clientX: 1200, clientY: 750 });
    const ctxMenu = screen.getByRole("menu", { name: "Row actions" });
    expect(clipped.contains(ctxMenu)).toBe(false);
    const copyItem = screen.getByRole("menuitem", { name: "Copy Row" });
    fireEvent.pointerDown(copyItem);
    fireEvent.click(copyItem);
    expect(onContextAction).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("menu", { name: "Row actions" })).not.toBeInTheDocument();
  });

  it.each([
    ["Dialog", Dialog],
    ["Drawer", Drawer],
  ])("portals %s out of a window drag region and keeps its controls and backdrop clickable", async (_name, Overlay) => {
    const user = userEvent.setup();
    const onOption = vi.fn();
    function Harness() {
      const [open, setOpen] = useState(false);
      return (
        <header className="eh-drag-region">
          <Button onClick={() => setOpen(true)}>Open overlay</Button>
          <Overlay
            open={open}
            onOpenChange={setOpen}
            title="Header overlay"
            footer={<Button onClick={() => setOpen(false)}>Cancel</Button>}
          >
            <Button onClick={onOption}>Option</Button>
          </Overlay>
        </header>
      );
    }
    const { container, unmount } = render(withProviders(<Harness />));
    const trigger = screen.getByRole("button", { name: "Open overlay" });
    const openOverlay = async () => {
      await user.click(trigger);
      return screen.getByRole("dialog", { name: "Header overlay" }).parentElement!;
    };

    const root = await openOverlay();
    expect(root.parentElement).toBe(document.body);
    expect(root).toHaveClass("eh-no-drag", "fixed", "inset-0", "z-50");
    expect(root.closest(".eh-drag-region")).toBeNull();
    // Toasts stay on the layer above.
    expect(within(container).getByLabelText("Notifications")).toHaveClass("z-[60]");

    await user.click(screen.getByRole("button", { name: "Option" }));
    expect(onOption).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();

    await user.click((await openOverlay()).querySelector('[aria-hidden="true"]')!);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

    await openOverlay();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    unmount();
  });
});
