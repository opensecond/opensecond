import { useState } from "react";
import {
  ActivityLoader,
  Badge,
  Button,
  Card,
  CardBody,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
  Checkbox,
  Chip,
  ContextMenu,
  Dialog,
  DialogBody,
  Drawer,
  DropdownMenu,
  EmptyState,
  IconButton,
  Input,
  ListRow,
  LivingEmberMark,
  Markdown,
  Popover,
  ProgressBar,
  Section,
  SegmentedControl,
  Select,
  Skeleton,
  SplitPane,
  Surface,
  Switch,
  Tab,
  TabList,
  TabPanel,
  Tabs,
  Textarea,
  Tooltip,
  contrastRatio,
  PALETTES,
  useTheme,
  useToast,
  type Appearance,
  type MenuEntry,
  Icon,
  APPEARANCE_LABELS,
} from "@/design-system/index.ts";

const SAMPLE_MARKDOWN = `### Turn summary & API verification

The local sidecar probed \`127.0.0.1:18990\`, verified the hut's machine key, and switched SSE streams to \`v=3\` with zero duplicate bubbles.

> **Tip:** Drag across any prose or table cell below to test native DOM text selection.

| Capability | Status | Notes |
| --- | --- | --- |
| Paper Dark & Light | Active | 14 semantic tokens synced from \`/api/theme\` |
| LiveTurnV3 Stream | Connected | Authoritative handoff on \`chat_message\` |
| HTML Report Pane | Ready | Runs inside the same compositor tree |

- [x] Verify **WCAG AA** contrast across surfaces
- [ ] Switch to Phase 2 flagship chat stream

\`\`\`typescript
export async function probeLocalHut(port: number): Promise<boolean> {
  const res = await fetch(\`http://127.0.0.1:\${port}/health\`);
  if (!res.ok) return false;
  const body = (await res.json()) as { ok?: boolean };
  return body.ok === true;
}
\`\`\`

Read the specification in [OpenSecond Docs](https://opensecond.ai).`;

/** Interactive Design System Gallery showcasing every token, primitive, state, and keyboard affordance. */
export function DesignSystemGallery() {
  const { choice, scheme, reducedMotion, setAppearance, setReducedMotion } = useTheme();
  const p = PALETTES[scheme];
  const { pushToast } = useToast();

  const [switchNotifications, setSwitchNotifications] = useState(true);
  const [switchKeepLit, setSwitchKeepLit] = useState(true);
  const [switchCompact, setSwitchCompact] = useState(false);
  const [checkAuto, setCheckAuto] = useState<boolean | "indeterminate">(true);
  const [checkMix, setCheckMix] = useState<boolean | "indeterminate">("indeterminate");
  const [searchValue, setSearchValue] = useState("local hut sidecar");
  const [notesValue, setNotesValue] = useState("Auto-growing composer draft up to six lines.\nPress Shift+Enter for a newline.");
  const [selectTarget, setSelectTarget] = useState("local-hut");
  const [tabValue, setTabValue] = useState("tokens");
  const [pillTabValue, setPillTabValue] = useState("all");
  const [dialogOpen, setDialogOpen] = useState(false);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [selectedRow, setSelectedRow] = useState("room-main");
  const [chips, setChips] = useState([
    { id: "ui", label: "Design System", selected: true },
    { id: "sse", label: "LiveTurnV3", selected: false },
    { id: "a11y", label: "WCAG AA", selected: true },
  ]);
  const [splitWidth, setSplitWidth] = useState(220);

  const menuEntries: MenuEntry[] = [
    { kind: "label", id: "grp-1", label: "Channel actions" },
    {
      id: "reply",
      label: "Quote reply",
      icon: <Icon name="message" className="h-3.5 w-3.5" />,
      shortcut: "R",
      onSelect: () => pushToast({ title: "Quoted selection", tone: "info" }),
    },
    {
      id: "copy",
      label: "Copy message",
      icon: <Icon name="copy" className="h-3.5 w-3.5" />,
      shortcut: "⌘C",
      onSelect: () => pushToast({ title: "Copied to clipboard", tone: "success" }),
    },
    { kind: "separator", id: "sep-1" },
    {
      id: "delete",
      label: "Archive channel",
      icon: <Icon name="trash" className="h-3.5 w-3.5" />,
      danger: true,
      onSelect: () => pushToast({ title: "Archive preview triggered", tone: "warn" }),
    },
  ];

  const swatchTokens: Array<{ name: string; value: string; contrastAgainst?: string }> = [
    { name: "ground", value: p.bgPrimary },
    { name: "sidebar", value: p.desktopSidebar },
    { name: "card", value: p.desktopRaised, contrastAgainst: p.bgPrimary },
    { name: "raised", value: p.popoverBg },
    { name: "ink", value: p.textPrimary, contrastAgainst: p.bgPrimary },
    { name: "ink muted", value: p.textSecondary, contrastAgainst: p.bgPrimary },
    { name: "ink faint", value: p.textTertiary, contrastAgainst: p.bgPrimary },
    { name: "cta", value: p.cta, contrastAgainst: p.bgPrimary },
    { name: "on cta", value: p.ctaFg, contrastAgainst: p.cta },
  ];

  return (
    <div className="h-full overflow-y-auto bg-[var(--eh-bg)] text-[var(--eh-text)]">
      {/* Sticky Gallery Inspector Bar */}
      <div className="sticky top-0 z-30 border-b border-[var(--eh-border)] bg-[var(--eh-bg)]/95 backdrop-blur-md">
        <div className="mx-auto flex max-w-[1160px] flex-wrap items-center justify-between gap-3 px-6 py-3">
          <div className="flex items-center gap-3">
            <LivingEmberMark size={28} state="working" alt="OpenSecond Design System" />
            <div>
              <div className="flex items-center gap-2">
                <h1 className="text-body font-semibold tracking-[-0.015em]">OpenSecond Design System</h1>
                <Badge tone="accent" dot>
                  {scheme === "dark" ? APPEARANCE_LABELS.dark : APPEARANCE_LABELS.light}
                </Badge>
              </div>
              <p className="text-caption text-[var(--eh-text-muted)]">
                Semantic token foundation synced 1:1 with <code className="font-mono text-micro">/api/theme</code>
              </p>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2.5">
            <SegmentedControl<Appearance>
              aria-label="Appearance mode"
              size="sm"
              value={choice.appearance}
              onChange={setAppearance}
              options={[
                { value: "light", label: APPEARANCE_LABELS.light },
                { value: "dark", label: APPEARANCE_LABELS.dark },
                { value: "system", label: APPEARANCE_LABELS.system },
              ]}
            />
            <Button
              size="sm"
              variant={reducedMotion ? "subtle" : "secondary"}
              onClick={() => setReducedMotion(!reducedMotion)}
              aria-pressed={reducedMotion}
            >
              {reducedMotion ? "Motion: Reduced" : "Motion: Full"}
            </Button>
          </div>
        </div>
      </div>

      <main className="mx-auto flex max-w-[1160px] flex-col gap-8 px-6 py-8">
        {/* 1. Living Ember Mark & Brand Language */}
        <section className="grid grid-cols-1 gap-4 lg:grid-cols-3">
          <Card className="lg:col-span-2">
            <CardHeader>
              <div>
                <CardTitle>The OpenSecond mark</CardTitle>
                <CardDescription>Compositor-only breathing animation across idle, working, and off-duty states.</CardDescription>
              </div>
              <Badge tone="info">SVG + CSS</Badge>
            </CardHeader>
            <CardBody className="flex flex-col gap-4">
              <div className="flex items-center gap-4">
                <LivingEmberMark size={40} state="idle" alt="Idle" />
                <LivingEmberMark size={40} state="working" alt="Working" />
                <LivingEmberMark size={28} state="offDuty" alt="Off duty" />
              </div>
              <div className="flex flex-wrap items-center justify-between gap-4 border-t border-[var(--eh-border-subtle)] pt-3">
                <ActivityLoader size="md" label="Thinking through layout tokens…" elapsed="12s" />
                <ActivityLoader size="sm" label="Reading files…" elapsed="3s" />
                <ActivityLoader size="sm" label="Reduced motion" elapsed="4s" reducedMotion />
              </div>
            </CardBody>
          </Card>

          <Card>
            <CardHeader>
              <div>
                <CardTitle>Typography Scale</CardTitle>
                <CardDescription>Optical hierarchy & tabular numerals.</CardDescription>
              </div>
            </CardHeader>
            <CardBody className="flex flex-col gap-2">
              <div className="text-page-title font-semibold leading-tight tracking-[-0.025em]">Display Heading</div>
              <div className="text-chat font-semibold tracking-[-0.015em]">Section Title</div>
              <div className="text-list leading-relaxed text-[var(--eh-text)]">Body prose tuned for sustained reading.</div>
              <div className="text-caption text-[var(--eh-text-muted)]">Secondary metadata · 12.5px muted</div>
              <div className="flex items-center justify-between border-t border-[var(--eh-border-subtle)] pt-2 text-caption">
                <code className="font-mono text-[var(--eh-text)]">GET /api/live?v=3</code>
                <span className="tabular-nums font-medium text-[var(--eh-text-faint)]">01:42 · 99.4%</span>
              </div>
            </CardBody>
          </Card>
        </section>

        {/* 2. Semantic Color Tokens & WCAG Contrast Matrix */}
        <Card>
          <CardHeader>
            <div>
              <CardTitle>Semantic Color Tokens & Live Contrast</CardTitle>
              <CardDescription>
                Zero hardcoded component hex colors — all surfaces, inks, and statuses derive from CSS variables.
              </CardDescription>
            </div>
            <Badge tone="success" dot>
              WCAG AA Verified
            </Badge>
          </CardHeader>
          <CardBody className="grid grid-cols-2 gap-2.5 sm:grid-cols-4 lg:grid-cols-7">
            {swatchTokens.map((item) => {
              const ratio = item.contrastAgainst ? contrastRatio(item.value, item.contrastAgainst) : null;
              return (
                <div
                  key={item.name}
                  className="flex flex-col overflow-hidden rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)]"
                >
                  <div style={{ backgroundColor: item.value }} className="h-11 w-full border-b border-[var(--eh-border-subtle)]" />
                  <div className="flex flex-col gap-0.5 px-2.5 py-2">
                    <span className="truncate text-caption font-semibold text-[var(--eh-text)]">{item.name}</span>
                    <div className="flex items-center justify-between gap-1">
                      <span className="font-mono text-micro text-[var(--eh-text-faint)]">{item.value}</span>
                      {ratio !== null && (
                        <span className="tabular-nums text-micro font-medium text-[var(--eh-text-muted)]">{ratio.toFixed(1)}:1</span>
                      )}
                    </div>
                  </div>
                </div>
              );
            })}
          </CardBody>
        </Card>

        {/* 3. Buttons & Action Triggers */}
        <Card>
          <CardHeader>
            <div>
              <CardTitle>Buttons, IconButtons & Keyboard Hints</CardTitle>
              <CardDescription>Five semantic variants, three density sizes, loading spinners, and shortcut badges.</CardDescription>
            </div>
          </CardHeader>
          <CardBody className="flex flex-col gap-4">
            <div className="flex flex-wrap items-center gap-2.5">
              <Button variant="primary" iconLeft={<Icon name="sparkles" className="h-3.5 w-3.5" />} shortcut="⌘↩">
                Primary Action
              </Button>
              <Button variant="secondary" iconLeft={<Icon name="folder-git" className="h-3.5 w-3.5" />} shortcut="⌘K">
                Secondary
              </Button>
              <Button variant="subtle" iconLeft={<Icon name="flame" className="h-3.5 w-3.5" />}>
                Subtle Accent
              </Button>
              <Button variant="ghost" iconLeft={<Icon name="sliders" className="h-3.5 w-3.5" />}>
                Ghost
              </Button>
              <Button variant="danger" iconLeft={<Icon name="trash" className="h-3.5 w-3.5" />}>
                Destructive
              </Button>
              <Button variant="secondary" loading>
                Connecting
              </Button>
              <Button variant="secondary" disabled>
                Disabled
              </Button>
            </div>
            <div className="flex flex-wrap items-center gap-2 border-t border-[var(--eh-border-subtle)] pt-3">
              <span className="mr-1 text-caption font-medium text-[var(--eh-text-muted)]">Sizes & IconButtons:</span>
              <Button size="sm" variant="secondary">
                Small 28px
              </Button>
              <Button size="md" variant="secondary">
                Medium 32px
              </Button>
              <Button size="lg" variant="primary">
                Large 36px
              </Button>
              <div className="mx-1 h-4 w-px bg-[var(--eh-border)]" />
              <IconButton
                aria-label="Search commands"
                tooltip="Command palette"
                shortcut="⌘K"
                variant="secondary"
                icon={<Icon name="search" className="h-4 w-4" />}
              />
              <IconButton
                aria-label="New chat"
                tooltip="New session"
                shortcut="⇧⌘N"
                variant="primary"
                icon={<Icon name="plus" className="h-4 w-4" />}
              />
              <IconButton
                aria-label="Notifications"
                tooltip="Alerts"
                variant="ghost"
                active
                icon={<Icon name="bell" className="h-4 w-4" />}
              />
              <IconButton
                aria-label="Settings"
                tooltip="Preferences"
                shortcut="⌘,"
                variant="subtle"
                icon={<Icon name="settings" className="h-4 w-4" />}
              />
            </div>
          </CardBody>
        </Card>

        {/* 4. Form Controls & Inputs */}
        <section className="grid grid-cols-1 gap-4 lg:grid-cols-2">
          <Card>
            <CardHeader>
              <div>
                <CardTitle>Inputs & Auto-Growing Textarea</CardTitle>
                <CardDescription>Clearable fields, validation messages, and Enter-to-send composer behavior.</CardDescription>
              </div>
            </CardHeader>
            <CardBody className="flex flex-col gap-3.5">
              <Input
                label="Filter workspace"
                value={searchValue}
                onChange={(e) => setSearchValue(e.target.value)}
                onClear={() => setSearchValue("")}
                leading={<Icon name="search" className="h-3.5 w-3.5" />}
                hint="Supports keyboard clear and ARIA validation hints."
              />
              <Input
                label="Endpoint override"
                defaultValue="http://127.0.0.1:18990"
                monospace
                error="Local hut already owns port 18990; choose another address to override."
              />
              <Textarea
                label="Composer draft"
                value={notesValue}
                onChange={(e) => setNotesValue(e.target.value)}
                maxRows={6}
                hint="Grows smoothly up to 6 lines for longer drafts."
              />
            </CardBody>
          </Card>

          <Card>
            <CardHeader>
              <div>
                <CardTitle>Switches, Checkboxes & Select</CardTitle>
                <CardDescription>Keyboard-accessible binary controls and floating listbox.</CardDescription>
              </div>
            </CardHeader>
            <CardBody className="flex flex-col gap-4">
              <Switch
                checked={switchNotifications}
                onCheckedChange={setSwitchNotifications}
                label="On duty"
                description="Runs scheduled watches and background tasks while connected."
              />
              <Switch
                checked={switchKeepLit}
                onCheckedChange={setSwitchKeepLit}
                label="Keep local hut lit"
                description="Keeps opensecond-server active when the desktop window closes."
              />
              <Switch checked={switchCompact} onCheckedChange={setSwitchCompact} label="Compact sidebar density" />
              <div className="flex flex-wrap gap-6 border-t border-[var(--eh-border-subtle)] pt-3">
                <Checkbox checked={checkAuto} onCheckedChange={(next) => setCheckAuto(next)} label="Auto-handoff live turn" />
                <Checkbox checked={checkMix} onCheckedChange={(next) => setCheckMix(next)} label="Indeterminate selection" />
              </div>
              <Select
                label="Channel execution target"
                value={selectTarget}
                onChange={setSelectTarget}
                options={[
                  { value: "local-hut", label: "This computer (Local Home)", description: "127.0.0.1:18990 · Connected" },
                  { value: "build-node", label: "Linux Runner Node", description: "Remote runner · 2 slots free" },
                  { value: "server", label: "Primary Server", description: "Fallback when pinned hut is offline" },
                ]}
              />
            </CardBody>
          </Card>
        </section>

        {/* 5. Badges, Chips, Progress & Skeletons */}
        <section className="grid grid-cols-1 gap-4 lg:grid-cols-2">
          <Card>
            <CardHeader>
              <div>
                <CardTitle>Badges & Interactive Chips</CardTitle>
                <CardDescription>Soft, solid, and outline pills with AA status text contrast.</CardDescription>
              </div>
            </CardHeader>
            <CardBody className="flex flex-col gap-4">
              <div className="flex flex-wrap gap-2">
                <Badge tone="neutral" dot>
                  Idle
                </Badge>
                <Badge tone="accent" dot>
                  Needs you · 3
                </Badge>
                <Badge tone="info" dot>
                  Working
                </Badge>
                <Badge tone="warn" dot>
                  Running
                </Badge>
                <Badge tone="success" dot>
                  Healthy
                </Badge>
                <Badge tone="danger" dot>
                  Offline
                </Badge>
              </div>
              <div className="flex flex-wrap gap-2">
                <Badge tone="accent" variant="solid">
                  Solid Accent
                </Badge>
                <Badge tone="success" variant="solid" icon={<Icon name="check" className="h-3 w-3" />}>
                  Passed
                </Badge>
                <Badge tone="info" variant="outline">
                  Outline Info
                </Badge>
              </div>
              <div className="flex flex-wrap gap-2 border-t border-[var(--eh-border-subtle)] pt-3">
                {chips.map((chip) => (
                  <Chip
                    key={chip.id}
                    label={chip.label}
                    selected={chip.selected}
                    onClick={() => setChips((prev) => prev.map((c) => (c.id === chip.id ? { ...c, selected: !c.selected } : c)))}
                    onRemove={() => setChips((prev) => prev.filter((c) => c.id !== chip.id))}
                    removeLabel={`Remove ${chip.label}`}
                  />
                ))}
              </div>
            </CardBody>
          </Card>

          <Card>
            <CardHeader>
              <div>
                <CardTitle>Progress Bars & Skeletons</CardTitle>
                <CardDescription>Determinate quota gauges, indeterminate activity, and reduced-motion-safe placeholders.</CardDescription>
              </div>
            </CardHeader>
            <CardBody className="flex flex-col gap-3.5">
              <ProgressBar label="5-hour account budget" value={38} showValue tone="accent" />
              <ProgressBar label="Weekly quota usage" value={74} showValue tone="warn" />
              <ProgressBar label="Rebuilding recall index" indeterminate tone="info" size="sm" />
              <div className="flex items-center gap-3 border-t border-[var(--eh-border-subtle)] pt-3">
                <Skeleton variant="circle" width={36} height={36} />
                <div className="flex flex-1 flex-col gap-2">
                  <Skeleton width="55%" />
                  <Skeleton width="85%" />
                </div>
              </div>
            </CardBody>
          </Card>
        </section>

        {/* 6. Sections, ListRows & Interactive Overlays */}
        <section className="grid grid-cols-1 gap-4 lg:grid-cols-2">
          <Card>
            <CardHeader>
              <div>
                <CardTitle>Sections, ListRows & ContextMenu</CardTitle>
                <CardDescription>Right-click any row below to inspect the viewport-clamped ContextMenu.</CardDescription>
              </div>
            </CardHeader>
            <CardBody>
              <ContextMenu items={menuEntries} aria-label="Sample row context menu">
                <Section
                  title="Workspace"
                  count={4}
                  collapsible
                  action={
                    <IconButton
                      size="sm"
                      aria-label="Add channel"
                      icon={<Icon name="plus" className="h-3.5 w-3.5" />}
                      onClick={() => pushToast({ title: "New channel action", tone: "info" })}
                    />
                  }
                >
                  <ListRow
                    title="Needs you"
                    leading={<Icon name="inbox" className="h-4 w-4 text-[var(--eh-text)]" />}
                    trailing={
                      <Badge tone="accent" variant="solid">
                        3
                      </Badge>
                    }
                    selected={selectedRow === "needs"}
                    onClick={() => setSelectedRow("needs")}
                  />
                  <ListRow
                    title="OpenSecond"
                    subtitle="Streaming reply · Tool trace open"
                    leading={<LivingEmberMark size={18} state="working" />}
                    unread
                    selected={selectedRow === "room-main"}
                    onClick={() => setSelectedRow("room-main")}
                  />
                  <ListRow
                    title="Desktop Architecture"
                    subtitle="Electron + Design System"
                    leading={<Icon name="layers" className="h-4 w-4 text-[var(--eh-info)]" />}
                    trailing={<span className="text-micro text-[var(--eh-text-faint)]">⌘1</span>}
                    selected={selectedRow === "room-arch"}
                    onClick={() => setSelectedRow("room-arch")}
                  />
                  <ListRow
                    title="Research Agent"
                    leading={<Icon name="bot" className="h-4 w-4 text-[var(--eh-text-muted)]" />}
                    selected={selectedRow === "room-agent"}
                    onClick={() => setSelectedRow("room-agent")}
                  />
                </Section>
              </ContextMenu>
            </CardBody>
          </Card>

          <Card>
            <CardHeader>
              <div>
                <CardTitle>Overlays, Tabs & Toasts</CardTitle>
                <CardDescription>Focus-trapped Dialog, Drawer, Popover, DropdownMenu, Tabs, and live Toasts.</CardDescription>
              </div>
            </CardHeader>
            <CardBody className="flex flex-col gap-4">
              <div className="flex flex-wrap items-center gap-2">
                <Button variant="primary" onClick={() => setDialogOpen(true)}>
                  Open Dialog
                </Button>
                <Button variant="secondary" onClick={() => setDrawerOpen(true)}>
                  Open Drawer
                </Button>
                <Popover
                  trigger={({ toggle, ...aria }) => (
                    <Button variant="secondary" onClick={toggle} {...aria}>
                      Runtime Popover
                    </Button>
                  )}
                >
                  {(close) => (
                    <div className="flex flex-col gap-2 p-1">
                      <div className="text-caption font-semibold">Channel Target & Model</div>
                      <p className="text-caption text-[var(--eh-text-muted)]">
                        Press <kbd className="font-mono">Esc</kbd> or click outside to dismiss cleanly.
                      </p>
                      <Button size="sm" variant="subtle" onClick={close}>
                        Done
                      </Button>
                    </div>
                  )}
                </Popover>
                <DropdownMenu
                  items={menuEntries}
                  aria-label="Gallery dropdown menu"
                  trigger={({ toggle, ...aria }) => (
                    <Button variant="ghost" iconRight={<Icon name="more-horizontal" className="h-4 w-4" />} onClick={toggle} {...aria}>
                      Menu
                    </Button>
                  )}
                />
                <Button
                  variant="subtle"
                  onClick={() =>
                    pushToast({
                      title: "Theme synced with local hut",
                      description: `Appearance: ${choice.appearance} (${scheme})`,
                      tone: "success",
                      action: { label: "Inspect", onClick: () => setDrawerOpen(true) },
                    })
                  }
                >
                  Trigger Toast
                </Button>
              </div>

              <Tabs value={tabValue} onValueChange={setTabValue}>
                <TabList aria-label="Sample underline tabs">
                  <Tab value="tokens" badge={<Badge tone="neutral">14</Badge>}>
                    Tokens
                  </Tab>
                  <Tab value="shortcuts">Shortcuts</Tab>
                  <Tab value="security">IPC Security</Tab>
                </TabList>
                <TabPanel value="tokens">
                  <Surface elevation="raised" padding="sm" className="text-caption text-[var(--eh-text-muted)]">
                    Underline tabs support roving <kbd className="font-mono">←</kbd>/<kbd className="font-mono">→</kbd> arrow focus.
                  </Surface>
                </TabPanel>
                <TabPanel value="shortcuts">
                  <Surface elevation="raised" padding="sm" className="text-caption text-[var(--eh-text-muted)]">
                    Global shortcuts map to <code className="font-mono">Cmd</code> on macOS and <code className="font-mono">Ctrl</code>{" "}
                    elsewhere.
                  </Surface>
                </TabPanel>
                <TabPanel value="security">
                  <Surface elevation="raised" padding="sm" className="text-caption text-[var(--eh-text-muted)]">
                    Preload enforces <code className="font-mono">contextIsolation: true</code> and{" "}
                    <code className="font-mono">sandbox: true</code>.
                  </Surface>
                </TabPanel>
              </Tabs>

              <Tabs value={pillTabValue} onValueChange={setPillTabValue} variant="pill">
                <TabList aria-label="Sample pill tabs">
                  <Tab value="all">All runs</Tab>
                  <Tab value="running">Running</Tab>
                  <Tab value="waiting">Needs you</Tab>
                </TabList>
              </Tabs>
            </CardBody>
          </Card>
        </section>

        {/* 7. Live SplitPane & EmptyState */}
        <Card>
          <CardHeader>
            <div>
              <CardTitle>SplitPane & EmptyState</CardTitle>
              <CardDescription>
                Drag the vertical sash, double-click to reset to default width, or resize from the keyboard with arrow keys.
              </CardDescription>
            </div>
            <Badge tone="neutral">Width: {splitWidth}px</Badge>
          </CardHeader>
          <CardBody>
            <div className="h-[230px] overflow-hidden rounded-[10px] border border-[var(--eh-border)] bg-[var(--eh-bg)]">
              <SplitPane
                widthPx={splitWidth}
                onWidthChange={setSplitWidth}
                minPx={160}
                maxPx={360}
                defaultPx={220}
                minOtherPx={260}
                paneLabel="Resize gallery preview pane"
                paneClassName="border-r border-[var(--eh-border)] bg-[var(--eh-bg)] p-3"
                contentClassName="bg-[var(--eh-bg)]"
                pane={
                  <div className="flex flex-col gap-1">
                    <span className="px-2 pb-1 text-micro font-semibold uppercase tracking-[0.06em] text-[var(--eh-text-faint)]">
                      Resizable Pane
                    </span>
                    <ListRow title="Main Channel" compact selected />
                    <ListRow title="Architecture" compact />
                    <ListRow title="Design Tokens" compact />
                  </div>
                }
              >
                <EmptyState
                  className="h-full py-6"
                  icon={<Icon name="command" className="h-5 w-5" />}
                  title="Ready for your next turn"
                  description="Start typing below or jump anywhere in your workspace with Cmd+K."
                  action={
                    <Button size="sm" variant="primary">
                      New Message
                    </Button>
                  }
                  secondaryAction={
                    <Button size="sm" variant="ghost">
                      Shortcuts
                    </Button>
                  }
                />
              </SplitPane>
            </div>
          </CardBody>
        </Card>

        {/* 8. Markdown + CodeBlock */}
        <Card>
          <CardHeader>
            <div>
              <CardTitle>Markdown & CodeBlock</CardTitle>
              <CardDescription>
                AST-rendered prose with full native text selection, GFM tables, task lists, and copyable code.
              </CardDescription>
            </div>
            <Tooltip content="Zero dangerouslySetInnerHTML">
              <Badge tone="success">AST Safe</Badge>
            </Tooltip>
          </CardHeader>
          <CardBody>
            <Markdown
              source={SAMPLE_MARKDOWN}
              onOpenLink={(href) => pushToast({ title: "External link intercepted", description: href, tone: "info" })}
            />
          </CardBody>
          <CardFooter className="justify-between">
            <span className="text-caption text-[var(--eh-text-faint)]">Select any phrase above to verify browser selection geometry.</span>
            <Button size="sm" variant="ghost" onClick={() => setDialogOpen(true)}>
              Inspect Modal
            </Button>
          </CardFooter>
        </Card>

        {/* 9. Phosphor Icon Weights */}
        <Card>
          <CardHeader>
            <div>
              <CardTitle>Phosphor Icon System</CardTitle>
              <CardDescription>
                Unified optical hierarchy across regular strokes, duotone landmarks, solid fills, and bold accents.
              </CardDescription>
            </div>
            <Badge tone="accent" variant="soft">
              4 Weights
            </Badge>
          </CardHeader>
          <CardBody className="grid grid-cols-2 gap-3 sm:grid-cols-4">
            {(["regular", "duotone", "fill", "bold"] as const).map((weight) => (
              <div
                key={weight}
                className="flex items-center gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3 py-2.5"
              >
                <Icon name="sparkles" weight={weight} className="h-5 w-5 text-[var(--eh-text)]" />
                <div className="flex flex-col">
                  <span className="text-caption font-semibold capitalize text-[var(--eh-text)]">{weight}</span>
                  <span className="text-micro text-[var(--eh-text-faint)]">
                    {weight === "regular"
                      ? "Secondary chrome"
                      : weight === "duotone"
                        ? "Selected & empty"
                        : weight === "fill"
                          ? "Active indicators"
                          : "Primary triggers"}
                  </span>
                </div>
              </div>
            ))}
          </CardBody>
        </Card>
      </main>

      <Dialog
        open={dialogOpen}
        onOpenChange={setDialogOpen}
        title="Modal Dialog Verification"
        description="Tests focus trapping, backdrop blur, Escape dismissal, and focus restoration."
        footer={
          <>
            <Button variant="ghost" onClick={() => setDialogOpen(false)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              onClick={() => {
                setDialogOpen(false);
                pushToast({ title: "Dialog confirmed", tone: "success" });
              }}
            >
              Confirm
            </Button>
          </>
        }
      >
        <DialogBody>
          <p className="text-list leading-relaxed text-[var(--eh-text-muted)]">
            Press{" "}
            <kbd className="rounded border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-1.5 py-0.5 font-mono text-micro">
              Tab
            </kbd>{" "}
            to cycle focus strictly within this dialog, or{" "}
            <kbd className="rounded border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-1.5 py-0.5 font-mono text-micro">
              Esc
            </kbd>{" "}
            to close and return focus to the trigger.
          </p>
          <Input label="Confirm token label" defaultValue="Paper Dark AA" />
        </DialogBody>
      </Dialog>

      <Drawer
        open={drawerOpen}
        onOpenChange={setDrawerOpen}
        title="Side Column Drawer"
        subtitle="Secondary column layout"
        footer={
          <Button variant="primary" onClick={() => setDrawerOpen(false)}>
            Close Drawer
          </Button>
        }
      >
        <div className="flex flex-col gap-3 text-list text-[var(--eh-text-muted)]">
          <p>Secondary task pages, approvals, and settings sub-panes dock smoothly inside a single BrowserWindow.</p>
          <Surface elevation="raised" padding="sm">
            <div className="font-semibold text-[var(--eh-text)]">Memory guardrail</div>
            <div className="mt-1 text-caption">Zero hidden BrowserWindow processes are spawned for auxiliary panels.</div>
          </Surface>
        </div>
      </Drawer>
    </div>
  );
}
