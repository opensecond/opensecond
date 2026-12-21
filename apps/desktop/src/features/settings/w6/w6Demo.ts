import type { W6Activity, W6CastMember, W6DecisionRow, W6Devices, W6ModelsChrome } from "./w6Model.ts";

/** `?demo=1`: Alex's Settings as the approved W6 frames draw them. */

export const W6_DEMO_ACTIVITY: W6Activity = {
  greeting: "Good morning, Alex.",
  summary: "Two jobs are running, four are on a schedule.",
  running: [
    {
      id: "hotels",
      role: "scout",
      title: "Comparing 3 hotels in Seattle",
      detail: "March offsite · in your browser · 4 min",
      progress: { value: 0.62, label: "3 of 5 sites" },
      canStop: true,
    },
    {
      id: "tests",
      role: "coder",
      title: "Last tests on Billing PR #419",
      detail: "Claude Code · Calico · 2 min",
      progress: { value: 0.8, label: "4 of 5 done" },
      canStop: true,
    },
  ],
  finished: [
    { id: "receipts", role: "everyday", title: "Sorted 14 receipts", detail: "Home admin · 3 min", at: "8:40 AM" },
    { id: "signins", role: "guard", title: "Checked 212 sign-ins, all fine", detail: "Every night · nothing to report", at: "6:00 AM" },
    { id: "brief", role: "lead", title: "Wrote your morning brief", detail: "Posted in OpenSecond · 5 items", at: "7:30 AM" },
  ],
  scheduled: [
    { id: "morning", role: "lead", title: "Morning brief", detail: "Weekdays at 7:30 AM", next: "Tomorrow", on: true },
    { id: "fare", role: "scout", title: "Watch the Toronto fare", detail: "Hourly until it’s under $320", next: "10:00 AM", on: true },
    {
      id: "rent",
      role: "everyday",
      title: "Rent to Dana · $2,400",
      detail: "Monthly on the 1st · asks first",
      next: "Fri, Jan 1",
      on: true,
    },
    { id: "weekly", role: "lead", title: "Weekly report", detail: "Sundays at 6:00 PM", next: "Sun, Dec 27", on: true },
    { id: "deps", role: "coder", title: "Dependency check", detail: "Mondays · off for the holidays", next: "Paused", on: false },
  ],
};

export const W6_DEMO_DEVICES: W6Devices = {
  home: { name: "Studio Mac", detail: "Works while this Mac is awake · your chats and memory stay here · up 3 days", running: true },
  devices: [
    {
      id: "studio",
      icon: "monitor",
      name: "Studio Mac",
      detail: "Server · you are here",
      status: "running",
      facts: [
        { k: "Assistant", v: "Claude · Max plan" },
        { k: "Running jobs", v: "2" },
        { k: "Uptime", v: "3 days" },
      ],
    },
    {
      id: "iphone",
      icon: "smartphone",
      name: "iPhone 16",
      detail: "Connected to Studio Mac",
      status: "online",
      facts: [
        { k: "Can", v: "Chat, approve, see tasks" },
        { k: "Notifications", v: "Waiting items only" },
        { k: "Last seen", v: "Now" },
      ],
    },
    {
      id: "chrome",
      icon: "chrome",
      name: "Chrome extension",
      detail: "Lets your teammates use your browser",
      status: "online",
      facts: [
        { k: "Profiles", v: "Personal, Northstar" },
        { k: "Sites allowed", v: "4" },
        { k: "Last used", v: "4 min ago" },
      ],
    },
    {
      id: "office",
      icon: "monitor",
      name: "Office iMac",
      detail: "Connected to Studio Mac",
      status: "offline",
      facts: [
        { k: "Last seen", v: "Fri, Dec 18 · 6:12 PM" },
        { k: "Can", v: "Chat and see tasks" },
      ],
      offlineActions: true,
    },
  ],
  pairing: { code: "OS-4821", address: "studio-mac.local:7240" },
};

export const W6_DEMO_MODELS: W6ModelsChrome = {
  models: [
    {
      id: "main",
      logo: "claude",
      title: "Main model",
      detail: "Thinking, planning and long tasks",
      choice: "Claude Opus · Max",
      choices: ["Claude Opus · Max", "Claude Sonnet · Max", "ChatGPT · Plus"],
    },
    {
      id: "fast",
      logo: "claude",
      title: "Fast model",
      detail: "Short replies, titles, summaries",
      choice: "Claude Haiku · Max",
      choices: ["Claude Haiku · Max", "Claude Sonnet · Max", "Llama 3.1 8B"],
    },
    {
      id: "research",
      logo: "openai",
      title: "Deep research",
      detail: "Long reading across many sources",
      choice: "ChatGPT · Plus",
      choices: ["ChatGPT · Plus", "Claude Opus · Max"],
    },
    {
      id: "offline",
      logo: "ollama",
      title: "Offline model",
      detail: "When there is no internet",
      choice: "Llama 3.1 8B",
      choices: ["Llama 3.1 8B", "Qwen3 32B"],
    },
  ],
  spaces: [
    { id: "personal", name: "Personal", detail: "Claude Max · Ollama when offline", share: "41% this week", most: true },
    { id: "calico", name: "Calico", detail: "Claude Team · ChatGPT Plus", share: "22% this week" },
    { id: "northstar", name: "Northstar", detail: "Claude Max, shared with Personal", share: "9% this week" },
  ],
  updateNotice: { title: "Extension update needed on Northstar", detail: "Version 0.9 is installed. 1.2 adds take-over and hand-back." },
  profiles: [
    { id: "personal", name: "Personal", detail: "alex@example.com · Profile 1", state: "paired" },
    { id: "northstar", name: "Northstar", detail: "alex@northstar.example.com · Profile 2", state: "update" },
  ],
  sitesFor: "Personal",
  sites: ["aircanada.com", "amazon.com", "opentable.com", "docs.google.com"],
};

export const W6_DEMO_DECISIONS: W6DecisionRow[] = [
  { id: "email", title: "Sending email", detail: "Drafts are always fine", value: "ask" },
  { id: "calendar", title: "Booking in your calendar", value: "ask" },
  { id: "groups", title: "Posting in group chats", value: "never" },
  { id: "commands", title: "Running commands on Studio Mac", detail: "Inside approved folders only", value: "allow" },
];

export const W6_DEMO_CAST: W6CastMember[] = [
  { id: "lead", role: "lead", name: "Lead", what: "Plans and asks" },
  { id: "coder", role: "coder", name: "Coder", what: "Calico repos" },
  { id: "scout", role: "scout", name: "Scout", what: "Research" },
  { id: "everyday", role: "everyday", name: "Everyday", what: "Home & money" },
  { id: "guard", role: "guard", name: "Guard", what: "Keeps watch" },
];
