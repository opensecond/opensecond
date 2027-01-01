import type { HostNavigation, HostSettingsTarget } from "@opensecond/client-kernel/host";
import type { BrowserMobileUiKit, BrowserPickedFile, BrowserWebViewProps, WebViewHandle } from "@opensecond/ext-browser/mobile";
import type { CloudVmMobileUiKit } from "@opensecond/ext-cloud-vm/mobile";
import type { DiaryMobileUiKit } from "@opensecond/ext-diary/mobile";
import type { FocusMobileUiKit } from "@opensecond/ext-focus/mobile";
import type { MemoryMobileUiKit } from "@opensecond/ext-memory/mobile";
import type { OpsMobileUiKit } from "@opensecond/ext-ops/mobile";
import { createElement, useMemo, type ComponentType, type ReactNode, type RefObject } from "react";
import * as RN from "react-native";
import type { EdgeInsets } from "react-native-safe-area-context";
import { minTap, useTheme } from "@/theme";
import * as UI from "@/ui";

const ZERO_INSETS: EdgeInsets = { top: 0, right: 0, bottom: 0, left: 0 };

type NavigationLike = {
  navigate?: (...args: never[]) => void;
  goBack?: () => void;
};

/** Adapts a React Navigation handle into the extension kernel's [`HostNavigation`] bridge. */
export function toMobileHostNavigation(navigation: NavigationLike | null | undefined): HostNavigation {
  const nav = navigation as {
    navigate?: (name: string, params?: Readonly<Record<string, unknown>>) => void;
    goBack?: () => void;
  } | null;
  return {
    openRoute(routeId: string, params?: Readonly<Record<string, unknown>>) {
      if (params === undefined) nav?.navigate?.(routeId);
      else nav?.navigate?.(routeId, params);
    },
    openSettings(target: HostSettingsTarget) {
      if (target.pane) {
        nav?.navigate?.("SettingsGroup", { group: target.pane, ...(target.section ? { focus: target.section } : {}) });
      } else {
        nav?.navigate?.("Settings");
      }
    },
    goBack: nav?.goBack ? () => nav.goBack?.() : undefined,
  };
}

let flashListLoaded = false;
let cachedFlashList: DiaryMobileUiKit["FlashList"];
function loadFlashList(): DiaryMobileUiKit["FlashList"] {
  if (flashListLoaded) return cachedFlashList;
  flashListLoaded = true;
  try {
    // eslint-disable-next-line @typescript-eslint/no-require-imports -- lazy optional native dep so Node suites with partial mocks stay clean
    const mod = require("@shopify/flash-list") as { FlashList?: DiaryMobileUiKit["FlashList"] };
    cachedFlashList = mod.FlashList;
  } catch {
    cachedFlashList = undefined;
  }
  return cachedFlashList;
}

type BrowserWebViewComponent = ComponentType<BrowserWebViewProps & { readonly ref?: RefObject<WebViewHandle | null> }>;

let webViewLoaded = false;
let cachedWebView: BrowserWebViewComponent | undefined;
function loadWebView(): BrowserWebViewComponent | undefined {
  if (webViewLoaded) return cachedWebView;
  webViewLoaded = true;
  try {
    // eslint-disable-next-line @typescript-eslint/no-require-imports -- lazy optional native dep so Node suites with partial mocks stay clean
    const mod = require("react-native-webview") as { WebView?: BrowserWebViewComponent };
    cachedWebView = mod.WebView;
  } catch {
    cachedWebView = undefined;
  }
  return cachedWebView;
}

let cachedKeyboardStickyView: BrowserMobileUiKit["KeyboardStickyView"] | null = null;
function loadKeyboardStickyView(): BrowserMobileUiKit["KeyboardStickyView"] {
  if (cachedKeyboardStickyView !== null) return cachedKeyboardStickyView;
  try {
    // eslint-disable-next-line @typescript-eslint/no-require-imports -- lazy optional native dep so Node suites with partial mocks stay clean
    const mod = require("react-native-keyboard-controller") as {
      KeyboardStickyView?: BrowserMobileUiKit["KeyboardStickyView"];
    };
    cachedKeyboardStickyView = mod.KeyboardStickyView ?? (({ children }: { readonly children?: ReactNode }) => children ?? null);
  } catch {
    cachedKeyboardStickyView = ({ children }: { readonly children?: ReactNode }) => children ?? null;
  }
  return cachedKeyboardStickyView;
}

let cachedStatusBar: BrowserMobileUiKit["StatusBar"] | null = null;
function loadStatusBar(): BrowserMobileUiKit["StatusBar"] {
  if (cachedStatusBar !== null) return cachedStatusBar;
  try {
    // eslint-disable-next-line @typescript-eslint/no-require-imports -- lazy optional native dep so Node suites with partial mocks stay clean
    const mod = require("expo-status-bar") as { StatusBar?: BrowserMobileUiKit["StatusBar"] };
    cachedStatusBar = mod.StatusBar ?? (() => null);
  } catch {
    cachedStatusBar = () => null;
  }
  return cachedStatusBar;
}

let cachedUseSafeAreaInsets: (() => EdgeInsets) | null = null;
function loadUseSafeAreaInsets(): () => EdgeInsets {
  if (cachedUseSafeAreaInsets !== null) return cachedUseSafeAreaInsets;
  try {
    // eslint-disable-next-line @typescript-eslint/no-require-imports -- lazy optional native dep so Node suites with partial mocks stay clean
    const mod = require("react-native-safe-area-context") as { useSafeAreaInsets?: () => EdgeInsets };
    cachedUseSafeAreaInsets = mod.useSafeAreaInsets ?? (() => ZERO_INSETS);
  } catch {
    cachedUseSafeAreaInsets = () => ZERO_INSETS;
  }
  return cachedUseSafeAreaInsets;
}

let cachedPillButton: BrowserMobileUiKit["PillButton"] | null = null;
function loadPillButton(): BrowserMobileUiKit["PillButton"] {
  if (cachedPillButton !== null) return cachedPillButton;
  cachedPillButton =
    (UI.PillButton as unknown as BrowserMobileUiKit["PillButton"] | undefined) ??
    (({ label, onPress, disabled, accessibilityLabel }) => createElement(UI.Button, { label, onPress, disabled, accessibilityLabel }));
  return cachedPillButton;
}

let cachedUploadHelpers: {
  validateUploadUri: (uri: string) => string | null;
  formatUploadName: (picked: BrowserPickedFile, nowMs: number) => string;
} | null = null;
function loadUploadHelpers() {
  if (cachedUploadHelpers !== null) return cachedUploadHelpers;
  try {
    // eslint-disable-next-line @typescript-eslint/no-require-imports -- lazy dep avoids pulling expo-file-system into unrelated tests
    const uploads = require("@/features/chat/uploads") as {
      uploadName: (picked: BrowserPickedFile, nowMs: number) => string;
    };
    // eslint-disable-next-line @typescript-eslint/no-require-imports -- lazy dep avoids pulling expo-file-system into unrelated tests
    const useUploads = require("@/features/chat/useUploads") as {
      refusalOf: (uri: string) => string | null;
    };
    cachedUploadHelpers = {
      validateUploadUri: useUploads.refusalOf,
      formatUploadName: uploads.uploadName,
    };
  } catch {
    cachedUploadHelpers = {
      validateUploadUri: () => null,
      formatUploadName: (picked, nowMs) => picked.name?.trim() || `file-${Math.floor(nowMs / 1000)}.bin`,
    };
  }
  return cachedUploadHelpers;
}

function announceAccessibility(text: string): void {
  try {
    RN.AccessibilityInfo?.announceForAccessibility?.(text);
  } catch {
    // Ignore outside native runtime.
  }
}

function withOptionalTestId(testID: string | undefined, element: ReactNode): ReactNode {
  return testID ? createElement(RN.View, { testID }, element) : element;
}

/** Builds the native UI kit injected into `@opensecond/ext-focus/mobile` views. */
export function useFocusMobileUiKit(): FocusMobileUiKit {
  const { scheme, colors, spacing, radius } = useTheme();
  return useMemo<FocusMobileUiKit>(
    () => ({
      View: RN.View as unknown as FocusMobileUiKit["View"],
      Text: UI.Text as unknown as FocusMobileUiKit["Text"],
      Pressable: RN.Pressable as unknown as FocusMobileUiKit["Pressable"],
      Screen: UI.Screen as unknown as FocusMobileUiKit["Screen"],
      Section: ({ title, footer, children }) =>
        createElement(
          UI.Section as ComponentType<{ title?: string; footer?: string; children?: ReactNode }>,
          { title, footer },
          children ?? null,
        ),
      ListRow: UI.ListRow as unknown as FocusMobileUiKit["ListRow"],
      Toggle: UI.Toggle,
      Button: UI.Button,
      Chip: UI.Chip,
      Loading: UI.Loading,
      ErrorState: UI.ErrorState,
      usePullRefresh: UI.usePullRefresh,
      theme: { scheme, colors, spacing, radius },
    }),
    [scheme, colors, spacing, radius],
  );
}

/** Builds the native UI kit injected into `@opensecond/ext-cloud-vm/mobile` views. */
export function useCloudVmMobileUiKit(): CloudVmMobileUiKit {
  const { scheme, colors, spacing, radius } = useTheme();
  return useMemo<CloudVmMobileUiKit>(
    () => ({
      theme: { scheme, colors, spacing, radius },
      View: RN.View as unknown as CloudVmMobileUiKit["View"],
      Text: UI.Text as unknown as CloudVmMobileUiKit["Text"],
      Card: ({ testID, children }) => withOptionalTestId(testID, createElement(UI.Card, null, children)) as ReactNode,
      Chip: ({ testID, label, tone, icon }) =>
        withOptionalTestId(testID, createElement(UI.Chip, { label, tone, icon: icon as UI.IconName | undefined })) as ReactNode,
      Button: ({ testID, label, icon, variant, disabled, block, onPress }) =>
        withOptionalTestId(
          testID,
          createElement(UI.Button, { label, icon: icon as UI.IconName | undefined, variant, disabled, block, onPress }),
        ) as ReactNode,
      Screen: UI.Screen as unknown as CloudVmMobileUiKit["Screen"],
    }),
    [scheme, colors, spacing, radius],
  );
}

/** Builds the native UI kit injected into `@opensecond/ext-ops/mobile` views. */
export function useOpsMobileUiKit(): OpsMobileUiKit {
  const { scheme, colors, spacing, radius } = useTheme();
  return useMemo<OpsMobileUiKit>(
    () => ({
      theme: { scheme, colors, spacing, radius },
      hairlineWidth: RN.StyleSheet.hairlineWidth,
      announce: announceAccessibility,
      View: RN.View as unknown as OpsMobileUiKit["View"],
      ScrollView: RN.ScrollView as unknown as OpsMobileUiKit["ScrollView"],
      Pressable: RN.Pressable as unknown as OpsMobileUiKit["Pressable"],
      Switch: RN.Switch as unknown as OpsMobileUiKit["Switch"],
      TextInput: RN.TextInput as unknown as OpsMobileUiKit["TextInput"],
      ActivityIndicator: RN.ActivityIndicator as unknown as OpsMobileUiKit["ActivityIndicator"],
      Text: UI.Text as unknown as OpsMobileUiKit["Text"],
      Button: ({ testID, label, variant, block, loading, disabled, onPress }) =>
        withOptionalTestId(testID, createElement(UI.Button, { label, variant, block, loading, disabled, onPress })) as ReactNode,
      Icon: UI.Icon as unknown as OpsMobileUiKit["Icon"],
      Sheet: ({ children, ...rest }) =>
        createElement(UI.Sheet as ComponentType<Omit<UI.SheetProps, "children"> & { children?: ReactNode }>, rest, children ?? null),
    }),
    [scheme, colors, spacing, radius],
  );
}

/** Builds the native UI kit injected into `@opensecond/ext-diary/mobile` views. */
export function useDiaryMobileUiKit(options?: { readonly emberTint?: string }): DiaryMobileUiKit {
  const { scheme, colors, spacing, radius, type } = useTheme();
  const emberTint = options?.emberTint;
  return useMemo<DiaryMobileUiKit>(() => {
    const version = Number.parseInt(String(RN.Platform.Version), 10);
    const isNativeBarItems = RN.Platform.OS === "ios" && version >= 26;
    const FlashList = loadFlashList();
    return {
      theme: {
        scheme,
        colors,
        spacing,
        radius,
        bodyFontSize: type.body.fontSize,
      },
      hairlineWidth: RN.StyleSheet.hairlineWidth,
      isNativeBarItems,
      emberTint,
      onAppStateBackground: (listener) => {
        const sub = RN.AppState.addEventListener("change", (state) => {
          if (state !== "active") listener();
        });
        return () => sub.remove();
      },
      View: RN.View as unknown as DiaryMobileUiKit["View"],
      Pressable: RN.Pressable as unknown as DiaryMobileUiKit["Pressable"],
      Text: UI.Text as unknown as DiaryMobileUiKit["Text"],
      TextInput: RN.TextInput as unknown as DiaryMobileUiKit["TextInput"],
      ScrollView: RN.ScrollView as unknown as DiaryMobileUiKit["ScrollView"],
      KeyboardAvoider: ({ children }) => createElement(UI.KeyboardAvoider, null, children ?? null),
      RefreshControl: RN.RefreshControl as unknown as DiaryMobileUiKit["RefreshControl"],
      Button: ({ testID, label, variant, icon, onPress }) =>
        withOptionalTestId(
          testID,
          createElement(UI.Button, {
            label,
            variant: variant as UI.ButtonVariant | undefined,
            icon: icon as UI.IconName | undefined,
            onPress,
          }),
        ) as ReactNode,
      EmptyState: UI.EmptyState as unknown as DiaryMobileUiKit["EmptyState"],
      Face: UI.Face,
      Icon: UI.Icon as unknown as DiaryMobileUiKit["Icon"],
      Loading: UI.Loading,
      SectionHeading: ({ children }) => createElement(UI.SectionHeading as ComponentType<{ children?: ReactNode }>, null, children ?? null),
      ActionSheet: UI.ActionSheet as unknown as DiaryMobileUiKit["ActionSheet"],
      ...(FlashList ? { FlashList } : {}),
    };
  }, [scheme, colors, spacing, radius, type.body.fontSize, emberTint]);
}

/** Builds the native UI kit and platform capabilities injected into `@opensecond/ext-browser/mobile` views. */
export function useBrowserMobileUiKit(): BrowserMobileUiKit {
  const { scheme, colors, spacing, radius, type, warm } = useTheme();
  const useSafeAreaInsets = loadUseSafeAreaInsets();
  const insets = useSafeAreaInsets();
  return useMemo<BrowserMobileUiKit>(() => {
    const KeyboardStickyView = loadKeyboardStickyView();
    const StatusBar = loadStatusBar();
    const PillButton = loadPillButton();
    const WebView = loadWebView();
    const uploadHelpers = loadUploadHelpers();
    const absoluteFillStyle: Readonly<Record<string, unknown>> = {
      position: "absolute",
      left: 0,
      right: 0,
      top: 0,
      bottom: 0,
    };
    return {
      theme: {
        scheme,
        colors: {
          ...colors,
          sun: warm.sun,
          sunInk: warm.sunInk,
          sunFill: warm.sunFill,
          sunLine: warm.sunLine,
          glassShadow: warm.glassShadow,
          okDot: warm.okDot,
          work: warm.work,
        },
        spacing,
        radius,
        minTap: 44,
        circleSize: warm.circle,
        calloutFontSize: type.callout.fontSize,
      },
      platformOs: RN.Platform.OS,
      insets,
      absoluteFillStyle,
      clipboard: {
        getString: async () => {
          const Clipboard = await import("expo-clipboard");
          return Clipboard.getStringAsync();
        },
      },
      filePicker: {
        pickPhoto: async (): Promise<BrowserPickedFile | null> => {
          const ImagePicker = await import("expo-image-picker");
          const result = await ImagePicker.launchImageLibraryAsync({ mediaTypes: ["images", "videos"], quality: 1 });
          if (result.canceled || !result.assets[0]) return null;
          const asset = result.assets[0];
          return { uri: asset.uri, name: asset.fileName, mimeType: asset.mimeType };
        },
        pickFile: async (): Promise<BrowserPickedFile | null> => {
          const DocumentPicker = await import("expo-document-picker");
          const result = await DocumentPicker.getDocumentAsync({ copyToCacheDirectory: true });
          if (result.canceled || !result.assets[0]) return null;
          return result.assets[0];
        },
      },
      validateUploadUri: uploadHelpers.validateUploadUri,
      formatUploadName: uploadHelpers.formatUploadName,
      floatingTopInset: UI.floatingTopInset,
      castRoleFor: UI.castRoleFor,
      View: RN.View as unknown as BrowserMobileUiKit["View"],
      Pressable: RN.Pressable as unknown as BrowserMobileUiKit["Pressable"],
      Text: UI.Text as unknown as BrowserMobileUiKit["Text"],
      TextInput: RN.TextInput as unknown as BrowserMobileUiKit["TextInput"],
      ActivityIndicator: RN.ActivityIndicator as unknown as BrowserMobileUiKit["ActivityIndicator"],
      KeyboardStickyView,
      StatusBar,
      ActionSheet: UI.ActionSheet as unknown as BrowserMobileUiKit["ActionSheet"],
      Button: UI.Button as unknown as BrowserMobileUiKit["Button"],
      PillButton,
      FloatingTopBar: UI.FloatingTopBar,
      GlassCircle: UI.GlassCircle as unknown as BrowserMobileUiKit["GlassCircle"],
      GlassPill: UI.GlassPill as unknown as BrowserMobileUiKit["GlassPill"],
      Icon: UI.Icon as unknown as BrowserMobileUiKit["Icon"],
      TeammateAvatar: UI.TeammateAvatar as unknown as BrowserMobileUiKit["TeammateAvatar"],
      TitleCapsule: UI.TitleCapsule,
      ...(WebView ? { WebView } : {}),
    };
  }, [scheme, colors, spacing, radius, type.callout.fontSize, warm, insets]);
}

/** Builds the native UI kit injected into `@opensecond/ext-memory/mobile` views. */
export function useMemoryMobileUiKit(): MemoryMobileUiKit {
  const { colors, radius, spacing } = useTheme();
  return useMemo<MemoryMobileUiKit>(
    () => ({
      theme: { colors, radius, spacing, minTap },
      minTap,
      View: RN.View as unknown as MemoryMobileUiKit["View"],
      Pressable: RN.Pressable as unknown as MemoryMobileUiKit["Pressable"],
      ScrollView: RN.ScrollView as unknown as MemoryMobileUiKit["ScrollView"],
      Screen: UI.Screen as unknown as MemoryMobileUiKit["Screen"],
      Section: ({ title, count, footer, children }) =>
        createElement(
          UI.Section as ComponentType<{ title?: string; count?: number; footer?: string; children?: ReactNode }>,
          { title, count, footer },
          children ?? null,
        ),
      Text: UI.Text as unknown as MemoryMobileUiKit["Text"],
      TextField: UI.TextField as unknown as MemoryMobileUiKit["TextField"],
      Button: UI.Button as unknown as MemoryMobileUiKit["Button"],
      Toggle: UI.Toggle as unknown as MemoryMobileUiKit["Toggle"],
      ListRow: UI.ListRow as unknown as MemoryMobileUiKit["ListRow"],
      Icon: UI.Icon as unknown as MemoryMobileUiKit["Icon"],
      EmptyState: UI.EmptyState as unknown as MemoryMobileUiKit["EmptyState"],
      ErrorState: UI.ErrorState as unknown as MemoryMobileUiKit["ErrorState"],
      Loading: UI.Loading as unknown as MemoryMobileUiKit["Loading"],
    }),
    [colors, radius, spacing],
  );
}

/** Shared generic native Mobile UI primitives injected into extensions so they need zero `apps/mobile/src/` imports. */
export interface MobileHostUiPrimitives {
  readonly HoldToConfirmButton: typeof UI.HoldToConfirmButton;
  readonly MintUndoStrip: typeof UI.MintUndoStrip;
  readonly NeedsYouHeader: typeof UI.NeedsYouHeader;
  readonly ActionSheet: typeof UI.ActionSheet;
  readonly Sheet: typeof UI.Sheet;
  readonly Chip: typeof UI.Chip;
  readonly StageTag: typeof UI.StageTag;
  readonly Button: typeof UI.Button;
  readonly Card: typeof UI.Card;
  readonly Text: typeof UI.Text;
  readonly Icon: typeof UI.Icon;
  readonly Segmented: typeof UI.Segmented;
}

/** Returns the shared generic Mobile UI primitives exposed to extension views (lazy to keep partial `@/ui` test mocks clean). */
export function getMobileHostUiPrimitives(): MobileHostUiPrimitives {
  return {
    HoldToConfirmButton: UI.HoldToConfirmButton,
    MintUndoStrip: UI.MintUndoStrip,
    NeedsYouHeader: UI.NeedsYouHeader,
    ActionSheet: UI.ActionSheet,
    Sheet: UI.Sheet,
    Chip: UI.Chip,
    StageTag: UI.StageTag,
    Button: UI.Button,
    Card: UI.Card,
    Text: UI.Text,
    Icon: UI.Icon,
    Segmented: UI.Segmented,
  };
}

/** Full theme-aware Mobile host UI kit combining shared generic primitives with core React Native building blocks. */
export interface MobileHostUiKit extends MobileHostUiPrimitives {
  readonly theme: ReturnType<typeof useTheme>;
  readonly hairlineWidth: number;
  readonly announce: (text: string) => void;
  readonly View: typeof RN.View;
  readonly Pressable: typeof RN.Pressable;
  readonly ScrollView: typeof RN.ScrollView;
  readonly TextInput: typeof RN.TextInput;
  readonly ActivityIndicator: typeof RN.ActivityIndicator;
}

/** Builds the shared theme-aware Mobile host UI kit for client extensions. */
export function useMobileHostUiKit(): MobileHostUiKit {
  const theme = useTheme();
  return useMemo<MobileHostUiKit>(
    () => ({
      ...getMobileHostUiPrimitives(),
      theme,
      hairlineWidth: RN.StyleSheet.hairlineWidth,
      announce: announceAccessibility,
      View: RN.View,
      Pressable: RN.Pressable,
      ScrollView: RN.ScrollView,
      TextInput: RN.TextInput,
      ActivityIndicator: RN.ActivityIndicator,
    }),
    [theme],
  );
}
