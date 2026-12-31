import type { CompositeScreenProps, NavigationProp, NavigatorScreenParams, RouteProp } from "@react-navigation/native";
import type { NativeStackNavigationOptions, NativeStackScreenProps } from "@react-navigation/native-stack";
import type { ChatFile } from "@/api";
import type { ThreadsContextTab } from "@/features/chat/threadsContext";
import type { SettingsFocus, GroupId as SettingsGroupId } from "@/features/settings/entries";
import type { PairRole } from "@/state/session";

export type TabParamList = {
  /** Chats list with inline search, Space filter chips, and teammate face rings. */
  Home: undefined;
  /** Profile, connected Apps, Notifications, Appearance, and Settings. */
  You: undefined;
};

export interface ChatTeammateContext {
  kind: "adjust" | "create";
  agentId?: string;
  agentName?: string;
  spaceName: string;
}

export type RootStackParamList = {
  SignIn: undefined;
  /** Pairing with a server: linking Home (`server`), moving (`switch`), or adding a fallback (`fallback`). */
  AddServer: { role: PairRole };
  /** The opensecond.ai account: sign in, start Ember Lite, or list devices (only in builds with the account on). */
  Account: { reason?: "setupEnvironment" | "startLite" } | undefined;
  Tabs: NavigatorScreenParams<TabParamList> | undefined;
  /** A room's chat; without `room`, the one last open. `draft` starts the message box with it (Talk on a task); `autoFocus` opens the keyboard once for explicit compose triggers; `fromTab` opens and closes with a crisp tab-style cross-fade instead of a horizontal stack push; `issuesView` selects Board vs Chat on `# issues` (defaults to Board). */
  Chat:
    | {
        room?: number;
        draft?: string;
        teammateContext?: ChatTeammateContext;
        autoFocus?: boolean;
        fromTab?: boolean;
        issuesView?: "board" | "chat";
        newThread?: boolean;
        spaceId?: number;
        agentId?: string;
      }
    | undefined;
  /** PR 5 finish-line detail screen for one work item (`GET /api/threads/{threadId}`). */
  IssueDetail: { threadId: number; key?: string; title?: string; spaceId?: number | null; hostRoomId?: number };
  /** PR 5 search screen for older Done (> 14 days), cancelled, and active issues. */
  OlderIssues: { spaceId?: number | null; hostRoomId?: number };
  /** Profile and quick access to day, tools, settings and account. */
  More: undefined;
  /** A room's threads and context (or the Space's All issues tracker when `mode` is `"issues"`). */
  Threads: { room: number; initialTab?: ThreadsContextTab; mode?: "threads" | "issues" };
  /** The room switcher. */
  Rooms: undefined;
  /** What waits on you, a card at a time: swipe or hold to approve (from the Waiting pill). */
  Waiting: undefined;
  /** Today, the projects and their tasks (from More: there is no Tasks tab). */
  TaskList: undefined;
  /** Your apps, account by account, grouped by Space or by app, with Local only and external memory. */
  Apps: undefined;
  /** A shared teammate joins your team: from an `opensecond://import/teammate/<slug>` link, or a pasted one. */
  ImportTeammate: { slug?: string } | undefined;
  Task: { id: number; details?: boolean };
  Project: { id: number };
  Area: { id: number };
  Today: undefined;
  /** A session's transcript ("r-…" runner, "w-<task>" worker); `agent` is a sub-agent's call id: only its own steps. */
  /**
   * A run on a device, by an old link: one that belongs to a task opens the task (ADR 0038); `transcript` (from inside
   * the task) shows the run itself.
   */
  Session: { id: string; agent?: string; title?: string; transcript?: boolean };
  /**
   * Run a task on one of your devices (ADR 0038): a machine, a folder or a worktree, then the first message. With `task`
   * the run is attached to it; without, a new task is made for it in the room open now.
   */
  RunOnDevice: { task?: number; title?: string } | undefined;
  /** Rename, from a task page's menu: `title` shows while the state hasn't the task. */
  RenameTask: { id: number; title: string };
  /** OpenSecond's browser, live, and taking it over. */
  Browser: undefined;
  /** A server file full screen: a picture, a video, a PDF, an HTML report. */
  File: { path: string; name: string; kind: ChatFile["kind"] };
  AboutYou: undefined;
  /** One fact OpenSecond keeps about you, to fix or forget ("people/x"). */
  Fact: { id: string };
  /** Settings' front door: the search, the groups, the suggestions. */
  Settings: undefined;
  /** One group of Settings ("ember", "connections"), on a screen of its own. */
  /**
   * A group of Settings; `focus`: a setting on it to open at once (Your ember's name, to type a new one; Privacy's
   * Built-in AI section, ringed).
   */
  SettingsGroup: { group: SettingsGroupId; focus?: SettingsFocus };
  /** What your ember thinks with: the model provider, its key and model, checked with the provider before it's saved. */
  Credentials: undefined;
  /** Your ember's model: the one every room answers with unless it has its own (a room's own: the strip under its name). */
  EmberModel: undefined;
  Agents: undefined;
  TeamDrawer: undefined;
  AgentDetail: { id: string; name?: string };
  GroupInfo: { room: number; name?: string };
  AgentInfo: { id: string; name?: string; room?: number };
  /** Option C ("One dial") model picker and per-Space account selector for an agent. */
  AgentThinking: { id: string; name?: string; room?: number };
  /** Every agent runtime on every device (Claude logins, the ACP agent, API keys): badge, health and switch. */
  Providers: undefined;
  /** One provider instance on one device: its label, accent, switch and health. */
  ProviderDetail: { device: string; id: string; label?: string };
  /** Add a provider: a full-height sheet in three steps (Provider, Identity, Config), from the server's descriptors. */
  AddProvider: undefined;
  /** One provider's Edit configuration: its identity and config form, secrets write-only. */
  EditProvider: { device: string; id: string; label?: string };
  /** Create or edit a failover pool of compatible provider instances. */
  PoolEditor: { id?: string; seedInstanceId?: string; seedDevice?: string } | undefined;
  /** Recent failover transitions across pools and instances. */
  FailoverHistory: { pool?: string; instance?: string } | undefined;
  /** Focus: how it keeps track of what each room is working on, and how it reads messages. */
  Focus: undefined;
  /** Generic dynamic route container for screens contributed by client extensions. */
  ExtensionRoute: { routeId: string; title?: string; params?: Record<string, unknown> };
  /** Phone push status and every room's notification settings. */
  Notifications: undefined;
  /** Per-room notification rules, mute duration presets, sound, preview privacy, and icon. */
  RoomNotifications: { room: number; roomName?: string };
  /** Huts: each computer the assistant works on, online or asleep, its accounts' room and live capacity. */
  Machines: undefined;
  /** Managed cloud VM live screen (Selkies WebRTC signaling, single-use viewer token, instant takeover). */
  LiveScreen: { vmId: string; hostname?: string };
  /** Pending approvals: what waits on you, then what waits on an approver; with `agent`, only that agent's. */
  Approvals: { agent?: string } | undefined;
  /** One approval request, its whole payload, and Approve or Reject when it waits on you. */
  Approval: { id: number };
  /** Your diary: your notes by day, newest first, with the assistant's entry for each day. */
  Diary: undefined;
  /** A quick note, its draft kept if it closes unsaved; with `uid`, one of your notes to change or delete. */
  QuickNote: { uid?: string } | undefined;
};

export type RootScreenProps<Name extends keyof RootStackParamList> = NativeStackScreenProps<RootStackParamList, Name>;

type TabProps<Name extends keyof TabParamList> = CompositeScreenProps<
  { navigation: NavigationProp<TabParamList, Name>; route: RouteProp<TabParamList, Name> },
  NativeStackScreenProps<RootStackParamList>
>;

/** A tab's screen: its tab's route and navigation, whose setOptions sets its own native header (TabHeader.tsx). */
export type TabScreenProps<Name extends keyof TabParamList> = Omit<TabProps<Name>, "navigation"> & {
  navigation: Omit<TabProps<Name>["navigation"], "setOptions"> & {
    setOptions: (options: Partial<NativeStackNavigationOptions>) => void;
  };
};

declare global {
  namespace ReactNavigation {
    // eslint-disable-next-line @typescript-eslint/no-empty-object-type -- React Navigation types useNavigation() through this empty interface
    interface RootParamList extends RootStackParamList {}
  }
}
