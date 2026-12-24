import type {
  Agent,
  AgentProvider,
  Approver,
  AreaTree,
  AuthDevice,
  BrowserInfo,
  CalendarPage,
  ChatFile,
  ChromePairing,
  ChromeProfile,
  DarkRoom,
  EnvironmentsPage,
  FactsPage,
  JobsPage,
  MachinePoint,
  MachinesPage,
  NodeCard,
  NodeLink,
  Note,
  Policy,
  Project,
  Report,
  RunnerRow,
  ScheduledPage,
  SetupPage,
  SwitchPage,
  Todo,
  TrustedRequester,
  UsageRow,
  WhatsAppState,
} from "@/api/types.ts";

function localIsoDay(offsetDays = 0): string {
  const d = new Date();
  d.setDate(d.getDate() + offsetDays);
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

function localTimeIso(offsetDays: number, hour: number, minute = 0): string {
  const d = new Date();
  d.setDate(d.getDate() + offsetDays);
  d.setHours(hour, minute, 0, 0);
  return d.toISOString();
}

export const PREVIEW_EXTRA_PROJECTS: readonly Project[] = [
  {
    id: 10,
    name: "Desktop Shell",
    goal: 1,
    priority: 1,
    kind: "deliverable",
    deadline: localIsoDay(5),
    hard: true,
    status: "active",
    open: 4,
    doneWeek: 7,
    health: "on_track",
    hoursLeft: 6,
  },
  {
    id: 11,
    name: "Design System",
    goal: 2,
    priority: 2,
    kind: "ongoing",
    deadline: null,
    hard: false,
    status: "active",
    open: 2,
    doneWeek: 5,
    health: "on_track",
    hoursLeft: 3,
  },
  {
    id: 12,
    name: "Local Home Runtime",
    goal: 1,
    priority: 2,
    kind: "deliverable",
    deadline: localIsoDay(9),
    hard: false,
    status: "active",
    open: 3,
    doneWeek: 3,
    health: "at_risk",
    hoursLeft: 8,
  },
  {
    id: 13,
    name: "Release Pipeline",
    goal: 2,
    priority: 3,
    kind: "deliverable",
    deadline: localIsoDay(2),
    hard: true,
    status: "paused",
    pausedUntil: localIsoDay(3),
    open: 2,
    doneWeek: 1,
    health: "late",
    hoursLeft: 4,
  },
];

export const PREVIEW_AREAS: readonly AreaTree[] = [
  {
    id: 101,
    pid: 10,
    name: "Renderer & Routing",
    status: "active",
    goal: "Single-window navigation and screen parity",
    about: "Router tables, split panes, and deep links.",
    state: "working",
    counts: { total: 9, done: 5, working: 2, needsYou: 1, notStarted: 1 },
    questions: [],
    findings: {
      total: 1,
      open: 1,
      landed: 0,
      partly: 1,
      notLanded: 0,
      superseded: 0,
      unchecked: 0,
      unlanded: [
        {
          id: 302,
          title: "Clamp split pane width on DPI change",
          landed: "partly",
          scan: 910,
          scanTitle: "Deep-link audit",
          fixedBy: 204,
          fixedByTitle: "Verify resize observer clamp",
          fixedByStatus: "working",
        },
      ],
    },
    tree: [
      {
        id: 204,
        title: "Wire calendar, diary, and file viewer routes",
        owner: "assistant",
        status: "working",
        state: "working",
        findings: { total: 1, open: 1 },
        kids: [{ id: 2041, title: "Port DST-safe week grid", owner: "assistant", status: "done", state: "done", kids: [] }],
      },
      {
        id: 205,
        title: "Confirm BusySendMode pill placement",
        owner: "owner",
        status: "waiting",
        state: "needs_you",
        action: "Pick composer pill layout",
        due: localIsoDay(1),
        kids: [],
      },
    ],
  },
  {
    id: 102,
    pid: 10,
    name: "Native Chrome & IPC",
    status: "active",
    about: "Preload bridge and credential vault.",
    state: "done",
    counts: { total: 4, done: 4, working: 0, needsYou: 0, notStarted: 0 },
    questions: [],
    findings: { total: 0, open: 0, landed: 0, partly: 0, notLanded: 0, superseded: 0, unchecked: 0, unlanded: [] },
    tree: [
      {
        id: 207,
        title: "Register opensecond:// protocol",
        owner: "assistant",
        status: "done",
        state: "done",
        doneAt: localTimeIso(-1, 14, 20),
        kids: [],
      },
    ],
  },
];

export const PREVIEW_TODOS: readonly Todo[] = [
  { id: 401, goal: 1, text: "Review desktop screen parity checklist", who: "owner", today: true, done: null, at: localTimeIso(-1, 9, 0) },
  {
    id: 402,
    goal: 1,
    text: "Verify headless Playwright screenshots",
    who: "assistant",
    today: true,
    done: null,
    at: localTimeIso(-1, 10, 0),
  },
  {
    id: 404,
    goal: 1,
    text: "Sign off on ADR 0040",
    who: "owner",
    today: false,
    done: localTimeIso(-2, 11, 30),
    at: localTimeIso(-3, 9, 0),
  },
];

export const PREVIEW_REPORT: Report = {
  concern: {
    title: "Deliver fast cross-platform desktop parity",
    why: "Unified local-first workspace across macOS, Windows, and Linux.",
  },
  weeks: [9, 12, 11, 15, 14, 18, 16, 21],
  weekStarts: [localIsoDay(-21), localIsoDay(-14), localIsoDay(-7), localIsoDay(0)],
  since: localIsoDay(-28),
  goals: [
    {
      id: 1,
      title: "Ship Electron Desktop",
      short: "Electron",
      done: 11,
      projects: [{ id: 10, name: "Desktop Shell", doneWeek: 7, open: 4, health: "on_track" }],
    },
    {
      id: 2,
      title: "Design Craftsmanship",
      short: "Design",
      done: 6,
      projects: [{ id: 11, name: "Design System", doneWeek: 5, open: 2, health: "on_track" }],
    },
  ],
  done: [
    { id: 207, title: "Register opensecond:// protocol", owner: "assistant", project: "Desktop Shell" },
    { id: 404, title: "Sign off on ADR 0040", owner: "owner", project: "Desktop Shell" },
  ],
};

export const PREVIEW_USAGE: readonly UsageRow[] = [
  {
    id: "primary",
    name: "Work Account",
    scope: "any",
    loggedIn: true,
    used5h: 34,
    resets5h: new Date(Date.now() + 2 * 3_600_000).toISOString(),
    used7d: 48,
    resets7d: new Date(Date.now() + 4 * 86_400_000).toISOString(),
    places: ["Workstation", "Server"],
    best: true,
  },
  {
    id: "backup",
    name: "Research Account",
    scope: "any",
    loggedIn: true,
    used5h: 79,
    resets5h: new Date(Date.now() + 3 * 3_600_000).toISOString(),
    used7d: 62,
    resets7d: new Date(Date.now() + 3 * 86_400_000).toISOString(),
    places: ["Workstation"],
    best: false,
  },
];

export const PREVIEW_AUTH_DEVICES: readonly AuthDevice[] = [
  {
    id: 1,
    name: "OpenSecond Desktop (Electron)",
    model: "desktop",
    created: localTimeIso(-14, 9, 0),
    seen: new Date(Date.now() - 30_000).toISOString(),
  },
  {
    id: 2,
    name: "Pocket Companion",
    model: "mobile",
    created: localTimeIso(-9, 15, 30),
    seen: new Date(Date.now() - 3_600_000).toISOString(),
  },
];

function buildMachineHistory(): MachinePoint[] {
  const now = Date.now();
  return [6, 4, 2, 1, 0].map((i) => ({
    at: new Date(now - i * 3_600_000).toISOString(),
    cpu: 0.24 + (i % 4) * 0.08,
    load: 3.1 + (i % 3) * 0.6,
    memAvail: (24 + i) * 1024 * 1024 * 1024,
    gpu: 0.16,
    vram: 6.5 * 1024 * 1024 * 1024,
    diskFree: 412 * 1024 * 1024 * 1024,
  }));
}

export const PREVIEW_MACHINES: MachinesPage = {
  at: new Date().toISOString(),
  thresholds: {
    minAvailableGb: 4,
    minFreeDiskGb: 15,
    maxLoadPerCore: 1.5,
    alertDiskGb: 10,
    warnDiskPct: 88,
    minCapRoomGb: 2,
    staleSeconds: 90,
    offlineSeconds: 300,
  },
  machines: [
    {
      id: "workstation-1",
      name: "Workstation",
      host: "workstation.local",
      platform: "linux",
      state: "ok",
      status: "Ready",
      seen: new Date(Date.now() - 12_000).toISOString(),
      age: 12,
      placeable: true,
      skipWhy: null,
      warnings: [],
      cpu: { cores: 16, load1: 4.2, usage: 0.29 },
      memory: { total: 64e9, available: 28e9, used: 36e9, swapTotal: 8e9, swapUsed: 0.4e9, pressure: "normal" },
      gpus: [{ index: 0, name: "RTX 4090", util: 0.22, memUsed: 6.4e9, memTotal: 24e9, temp: 54, power: 118, procs: [] }],
      disks: [{ path: "/", total: 1e12, free: 412e9 }],
      battery: null,
      runner: { sessions: 2, queued: 1, open: 3, claude: 4, claudeRss: 980e6, rss: 1.4e9, cap: null },
      sessions: [
        {
          id: "r-demo01",
          title: "Port desktop views",
          status: "running",
          running: true,
          doing: "Checking contrast",
          account: "primary",
          accountName: "Work Account",
          used5h: 34,
          used7d: 48,
          limitedUntil: null,
        },
      ],
      history: buildMachineHistory(),
    },
    {
      id: "laptop-air",
      name: "Field Laptop",
      host: "laptop.local",
      platform: "darwin",
      state: "warn",
      status: "Low disk",
      seen: new Date(Date.now() - 45_000).toISOString(),
      age: 45,
      placeable: true,
      skipWhy: null,
      warnings: [{ level: "warn", text: "Disk 89% full" }],
      cpu: { cores: 10, load1: 2.1, usage: 0.21 },
      memory: { total: 24e9, available: 8e9, used: 16e9, swapTotal: 2e9, swapUsed: 0.2e9, pressure: "warn" },
      gpus: [],
      disks: [{ path: "/System/Volumes/Data", total: 512e9, free: 42e9 }],
      battery: { percent: 74, plugged: false, state: "discharging", minutesLeft: 310 },
      runner: { sessions: 0, queued: 0, open: 1, claude: 1, claudeRss: 240e6, rss: 310e6, cap: null },
      sessions: [],
      history: buildMachineHistory(),
    },
    {
      id: "build-box",
      name: "Archive Node",
      host: "archive.internal",
      platform: "linux",
      state: "offline",
      status: "Asleep",
      seen: new Date(Date.now() - 4 * 3_600_000).toISOString(),
      age: 14400,
      placeable: false,
      skipWhy: "No heartbeat",
      warnings: [],
      cpu: { cores: 8, load1: 0.4, usage: 0.05 },
      memory: { total: 32e9, available: 26e9, used: 6e9, swapTotal: 0, swapUsed: 0, pressure: "normal" },
      gpus: [],
      disks: [{ path: "/", total: 500e9, free: 380e9 }],
      battery: null,
      runner: { sessions: 0, queued: 0, open: 0, claude: 0, claudeRss: 0, rss: 120e6, cap: null },
      sessions: [],
      history: [],
    },
  ],
};

export const PREVIEW_RUNNERS: readonly RunnerRow[] = [
  {
    name: "workstation-1",
    place: "Workstation",
    source: "local",
    url: "",
    platform: "linux",
    version: "0.1.0",
    connected: true,
    lastSeen: new Date().toISOString(),
  },
  {
    name: "laptop-air",
    place: "Field Laptop",
    source: "remote",
    url: "",
    platform: "darwin",
    version: "0.1.0",
    connected: true,
    lastSeen: new Date().toISOString(),
  },
];

export const PREVIEW_JOBS: JobsPage = {
  at: new Date().toISOString(),
  mac: { ok: true, error: null },
  jobs: [
    {
      id: "unit:vite-dev",
      place: "Linux PC",
      kind: "worker",
      name: "electron-preview.service",
      title: "Preview server check",
      what: "Worker",
      task: { id: 204, title: "Verify SSE v3 authoritative turn handoff", status: "working" },
      tasks: [204],
      linked: "worker",
      state: "running",
      since: new Date(Date.now() - 42 * 60_000).toISOString(),
      cpu: 18.4,
      cpuTime: 145,
      memory: 640 * 1024 * 1024,
      last: { text: "Running component tests", at: new Date(Date.now() - 25_000).toISOString(), from: "log" },
      active: new Date(Date.now() - 15_000).toISOString(),
      cwd: "~/Documents/opensecond/apps/desktop",
      command: "pnpm --filter @opensecond/desktop run check",
      ports: [5173, 18990],
      stop: true,
      clear: false,
    },
    {
      id: "unit:nightly-sync",
      place: "Linux PC",
      kind: "launchd",
      name: "opensecond-nightly-index.service",
      title: "Nightly symbol index",
      what: "Timer unit",
      task: null,
      tasks: [],
      state: "failed",
      since: new Date(Date.now() - 3 * 3_600_000).toISOString(),
      ended: new Date(Date.now() - 178 * 60_000).toISOString(),
      exit: "exit 1",
      cpu: 0,
      cpuTime: 19,
      memory: 180 * 1024 * 1024,
      last: { text: "Timed out waiting for lock", at: new Date(Date.now() - 178 * 60_000).toISOString(), from: "log" },
      active: new Date(Date.now() - 178 * 60_000).toISOString(),
      cwd: "~/Documents/opensecond",
      command: "opensecond-server index",
      ports: [],
      stop: false,
      clear: true,
    },
    {
      id: "service:hut",
      place: "Linux PC",
      kind: "server",
      name: "opensecond-hut.service",
      title: "Local OpenSecond server",
      what: "Server",
      task: null,
      tasks: [],
      state: "running",
      since: new Date(Date.now() - 8 * 3_600_000).toISOString(),
      cpu: 1.8,
      cpuTime: 320,
      memory: 112e6,
      active: new Date(Date.now() - 5_000).toISOString(),
      cwd: "~/.local/share/opensecond/hut",
      command: "opensecond-server serve",
      ports: [18990],
      stop: false,
      clear: false,
    },
  ],
};

export const PREVIEW_ENVIRONMENTS: EnvironmentsPage = {
  at: new Date().toISOString(),
  summary: { ok: 4, warn: 1, down: 0 },
  groups: [
    {
      id: "connections",
      title: "Data sources",
      items: [
        {
          id: "calendar",
          group: "connections",
          name: "Calendar",
          icon: "calendar",
          tint: "blue",
          state: "ok",
          status: "Synced",
          detail: "3 calendars",
          facts: [{ label: "Calendars", value: "3" }],
          lists: [],
          actions: [{ id: "check", label: "Check now" }],
        },
        {
          id: "gmail",
          group: "connections",
          name: "Mail",
          icon: "envelope",
          tint: "orange",
          state: "ok",
          status: "Connected",
          detail: "Read-only triage",
          facts: [{ label: "Account", value: "workspace@example.com" }],
          lists: [],
          actions: [{ id: "check", label: "Check now" }],
        },
        {
          id: "slack",
          group: "connections",
          name: "Slack",
          icon: "number",
          tint: "purple",
          state: "warn",
          status: "Cooldown",
          detail: "Auto-reconnect",
          facts: [{ label: "Workspace", value: "HQ" }],
          lists: [],
          actions: [{ id: "repair", label: "Reconnect" }],
        },
      ],
    },
    {
      id: "runners",
      title: "Runners",
      items: [
        {
          id: "runner-hub",
          group: "runners",
          name: "Runner Fleet",
          icon: "server.rack",
          tint: "green",
          state: "ok",
          status: "2 online",
          detail: "Workstation ready",
          facts: [{ label: "Primary", value: "workstation-1" }],
          lists: [],
          actions: [{ id: "check", label: "Probe" }],
        },
        {
          id: "browser",
          group: "browser",
          name: "Remote Browser",
          icon: "globe",
          tint: "teal",
          state: "ok",
          status: "Ready",
          detail: "Chromium session",
          facts: [{ label: "Driver", value: "Agent" }],
          lists: [],
          actions: [{ id: "check", label: "Check" }],
        },
      ],
    },
  ],
};

export const PREVIEW_SCHEDULED: ScheduledPage = {
  items: [
    {
      id: "watch:12",
      kind: "watch",
      title: "Watch CI train & bundle checks",
      nextAt: new Date(Date.now() + 24 * 60_000).toISOString(),
      repeat: "every 15m",
      room: 2,
      note: "All unit suites passing.",
      noteAt: new Date(Date.now() - 4 * 60_000).toISOString(),
      tasks: [{ id: 204, title: "Verify SSE v3 turn handoff", status: "working" }],
      watch: 12,
      checkin: null,
    },
    {
      id: "routine:morning",
      kind: "routine",
      title: "Morning priority digest",
      nextAt: localTimeIso(1, 8, 30),
      repeat: "weekdays at 8:30 AM",
      room: 1,
      note: "Quiet hours 22:30–07:30.",
      tasks: [],
      watch: null,
      checkin: null,
    },
  ],
};

export const PREVIEW_CALENDAR: CalendarPage = {
  from: localIsoDay(-3),
  to: localIsoDay(7),
  at: new Date().toISOString(),
  note: null,
  events: [
    {
      id: "evt-allday",
      title: "Desktop Parity Freeze Window",
      start: localTimeIso(0, 0, 0),
      end: localTimeIso(1, 0, 0),
      allDay: true,
      calendar: "Work",
      location: null,
      notes: "",
      people: 4,
      day: localIsoDay(0),
      kind: "event",
    },
    {
      id: "evt-standup",
      title: "Architecture & Parity Sync",
      start: localTimeIso(0, 9, 30),
      end: localTimeIso(0, 10, 30),
      allDay: false,
      calendar: "Work",
      location: "Studio B",
      notes: "Review Phase 4 route bindings.",
      people: 5,
      day: localIsoDay(0),
      kind: "meeting",
    },
    {
      id: "evt-conflict",
      title: "Design Critique",
      start: localTimeIso(0, 10, 0),
      end: localTimeIso(0, 11, 15),
      allDay: false,
      calendar: "Design",
      location: "Live",
      notes: "Inspect Paper Light vs Dark contrast.",
      people: 3,
      day: localIsoDay(0),
      kind: "meeting",
    },
  ],
  items: [
    {
      kind: "decide",
      day: localIsoDay(0),
      task: 205,
      key: "E-205",
      project: 10,
      title: "BusySendMode pill placement",
      hard: false,
      status: "waiting",
      action: "Pick pill layout",
    },
    {
      kind: "today",
      day: localIsoDay(0),
      task: 204,
      key: "E-204",
      project: 10,
      title: "Finish contrast check",
      hard: false,
      status: "working",
    },
  ],
};

export const PREVIEW_NOTES: readonly Note[] = [
  {
    uid: "note-today-1",
    who: "owner",
    day: localIsoDay(0),
    at: localTimeIso(0, 8, 45),
    text: "Keep Dark Room always dark via token map override.",
    created: localTimeIso(0, 8, 45),
    updated: localTimeIso(0, 8, 45),
  },
  {
    uid: "assistant-today",
    who: "assistant",
    day: localIsoDay(0),
    at: localTimeIso(0, 12, 0),
    text: "Closed 4 steps across Desktop Shell and Design System.",
    created: localTimeIso(0, 12, 0),
    updated: localTimeIso(0, 12, 0),
  },
];

export const PREVIEW_DARK_ROOM: DarkRoom = {
  model: "DeepSeek V4.1 Flash",
  where: "DeepSeek V4.1 Flash · Isolated Room",
  busy: false,
  chat: [
    { id: 1, role: "user", text: "Compare SQLite WAL vs snapshots.", at: localTimeIso(0, 8, 12) },
    {
      id: 2,
      role: "assistant",
      text: "WAL enables concurrent reads; `VACUUM INTO` takes point-in-time snapshots.",
      at: localTimeIso(0, 8, 12),
    },
  ],
};

export const PREVIEW_BROWSER: BrowserInfo = {
  connected: true,
  url: "https://docs.opensecond.ai/architecture/adr-0040",
  title: "ADR 0040 — Electron Desktop",
  driver: "Ember",
  task: 204,
  control: "agent",
  handoff: null,
  at: new Date().toISOString(),
  chromeUI: false,
  device: null,
  tabs: [{ id: 1, url: "https://docs.opensecond.ai/architecture/adr-0040", title: "ADR 0040", active: true }],
  fileRequest: null,
};

export const PREVIEW_FACTS: FactsPage = {
  facts: [
    {
      id: "person-alex",
      category: "people",
      title: "Alex Rivera",
      text: "Systems architect leading sidecar runtime.",
      source: "Chat",
      updated: localTimeIso(-1, 15, 0),
      important: true,
      chats: ["Desktop Shell"],
      project: "Desktop Shell",
      profile: "pin",
    },
    {
      id: "pref-1",
      category: "preferences",
      title: "Concise status",
      text: "Prefer tabular numbers and file links.",
      source: "Room 1",
      updated: localTimeIso(-3, 10, 0),
      profile: "pin",
    },
    {
      id: "work-1",
      category: "work",
      title: "Single BrowserWindow",
      text: "Secondary views render as lazy routes.",
      source: "ADR 0040",
      updated: localTimeIso(-2, 9, 30),
    },
  ],
  lessons: [{ id: 1, text: "Validate contrast ratios before persisting accents.", at: localTimeIso(-2, 12, 0) }],
  trials: [
    {
      id: 71,
      text: "Wait for checks before PRs.",
      at: localTimeIso(-1, 10, 0),
      ends: localTimeIso(6, 10, 0),
      said: "Run checks first.",
      lesson: "Include verification output",
    },
  ],
};

export const PREVIEW_SWITCHES: SwitchPage = {
  at: new Date().toISOString(),
  account: "Work Account",
  live: true,
  mcp: [
    {
      name: "opensecond-core",
      state: "connected",
      error: null,
      source: "built-in",
      kind: "core",
      on: true,
      fixed: true,
      note: "Tasks, goals, rooms",
    },
    {
      name: "slack-socket",
      state: "needs-auth",
      error: "Token refresh queued",
      source: "mcp",
      kind: "chat",
      on: false,
      fixed: false,
      note: null,
    },
  ],
  skills: [{ name: "desktop-audit", description: "Checks semantic tokens and contrast.", source: "workspace", on: true }],
  note: null,
};

export const PREVIEW_CHROME: readonly ChromeProfile[] = [
  {
    id: 1,
    name: "work-chrome",
    label: "Work",
    email: "workspace@example.com",
    machine: "workstation-1",
    os: "Linux",
    version: "1.4.2",
    browser: "Chrome 132",
    outdated: false,
    connected: true,
    seen: new Date(Date.now() - 25_000).toISOString(),
    created: localTimeIso(-20, 10, 0),
    grant: null,
    paused: null,
    control: "owner",
    handoff: null,
    task: null,
    tasks: [],
  },
];

export const PREVIEW_CHROME_PAIRING: readonly ChromePairing[] = [];

export const PREVIEW_PROVIDER: AgentProvider = {
  provider: "anthropic",
  keySet: true,
  keyHint: "…49a2",
  baseUrl: "https://api.anthropic.com",
  model: "claude-sonnet-4-5",
  fastModel: "claude-haiku-4-5",
  checkedAt: new Date(Date.now() - 300_000).toISOString(),
  usable: true,
  inUse: true,
};

export const PREVIEW_AGENTS: readonly Agent[] = [
  {
    id: "main",
    name: "Ember",
    principal: "owner",
    room: 1,
    enabled: true,
    pendingApprovals: 0,
    persona: "Workspace assistant.",
    workerShell: false,
  },
  {
    id: "release-bot",
    name: "Release Steward",
    principal: "agent:release-bot",
    room: 5,
    enabled: true,
    pendingApprovals: 1,
    persona: "Release monitor.",
    project: 13,
    workerShell: false,
  },
  {
    id: "proof",
    name: "Proof",
    principal: "Northwind",
    room: 8,
    enabled: true,
    pendingApprovals: 1,
    persona: "Checks Northwind's copy and claims before they go out; asks before it replies to anyone.",
    workerShell: false,
  },
];

export const PREVIEW_AGENT_POLICIES: Record<string, Policy[]> = {
  main: [],
  proof: [
    { kind: "send", approver: "owner", approvers: ["owner"] },
    { kind: "create", approver: "none", approvers: ["none"] },
  ],
  "release-bot": [
    { kind: "deploy", approver: "owner", approvers: ["owner"] },
    { kind: "send", approver: "owner", approvers: ["owner", "ops-lead"] },
  ],
};

export const PREVIEW_APPROVERS: readonly Approver[] = [
  { id: "ops-lead", name: "Ops Approver", slackWorkspace: "T01234", slackUser: "U98765", webhookUrl: null, link: true },
];

export const PREVIEW_TRUSTED_REQUESTERS: readonly TrustedRequester[] = [
  { requester: "Engineering CI", agent: "release-bot", channel_kind: "app", workspace: "ci", user: "ci-runner" },
];

export const PREVIEW_NODE_CARD: NodeCard = {
  room: 1,
  summary: "Goal: Desktop parity with --eh-* tokens.\nStatus: Views and settings synced.",
  updatedAt: new Date(Date.now() - 1_800_000).toISOString(),
};

export const PREVIEW_NODE_LINKS: readonly NodeLink[] = [
  {
    id: 1,
    from: 1,
    to: 2,
    peer: 2,
    peerName: "Desktop Shell",
    kind: "depends_on",
    direction: "outgoing",
    note: "Router outlets",
    createdAt: localTimeIso(-1, 10, 0),
    updatedAt: localTimeIso(-1, 10, 0),
  },
];

const SAMPLE_SVG_MARKUP = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 360" width="640" height="360"><rect width="640" height="360" rx="18" fill="#201a16"/><circle cx="140" cy="180" r="36" fill="#e06a3b"/></svg>`;

export const PREVIEW_SAMPLE_FILES: readonly ChatFile[] = [
  {
    name: "architecture-overview.svg",
    kind: "image",
    url: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(SAMPLE_SVG_MARKUP)}`,
  },
  {
    name: "desktop-parity-notes.md",
    kind: "file",
    url: "preview://file/desktop-parity-notes.md",
  },
  {
    name: "calendarLayout.ts",
    kind: "file",
    url: "preview://file/calendarLayout.ts",
  },
  {
    name: "runtime-profile.html",
    kind: "file",
    url: "preview://runtime-profile.html",
  },
  {
    name: "spec-v1.pdf",
    kind: "file",
    url: "preview://file/spec-v1.pdf",
  },
  {
    name: "deploy-bundle.sh",
    kind: "file",
    url: "preview://file/deploy-bundle.sh",
  },
];

export const PREVIEW_FILE_TEXT_CONTENT: Record<string, string> = {
  "preview://file/desktop-parity-notes.md": "# Desktop Notes\n\nAll screens share `--eh-*` tokens synced with `/api/theme`.",
  "preview://file/calendarLayout.ts": "export interface LayoutBlock { id: string; topPx: number; heightPx: number; }",
  "preview://file/deploy-bundle.sh": "#!/usr/bin/env bash\necho preview\n",
};

export const PREVIEW_SETUP: SetupPage = {
  items: [
    { id: "agent", state: "ready", detail: "Agent CLI ready." },
    { id: "provider", state: "ready", detail: "Anthropic API key saved." },
    { id: "accounts", state: "ready", detail: "2 accounts logged in." },
    { id: "devices", state: "ready", detail: "2 devices signed in." },
    { id: "mac", state: "ready", detail: "Online." },
    { id: "chrome", state: "ready", detail: "1 profile paired." },
    { id: "gmail", state: "ready", detail: "personal signed in." },
    { id: "slack", state: "missing", detail: "No Slack token." },
    { id: "whatsapp", state: "missing", detail: "Unlinked." },
  ],
};

export const PREVIEW_WHATSAPP: WhatsAppState = {
  on: true,
  state: "unlinked",
  number: null,
  error: null,
  linking: false,
  chats: [],
  sent: [],
};
