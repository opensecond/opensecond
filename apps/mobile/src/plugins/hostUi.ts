import type { HostUiBridge, HostUiConfirmOptions, HostUiNotifyOptions } from "@opensecond/client-kernel/host";
import type { AlertButton, AlertOptions } from "react-native";

/** Signature matching React Native's `Alert.alert`. */
export type MobileAlertFn = (title: string, message?: string, buttons?: AlertButton[], options?: AlertOptions) => void;

/** Optional platform overrides for [`createMobileHostUi`], useful in tests and custom shells. */
export interface CreateMobileHostUiOptions {
  readonly alert?: MobileAlertFn;
  readonly notify?: (options: HostUiNotifyOptions) => void;
  readonly copyText?: (text: string) => Promise<boolean>;
  readonly openExternal?: (url: string) => Promise<boolean>;
}

async function loadAlert(): Promise<MobileAlertFn | undefined> {
  try {
    const rn = await import("react-native");
    if (typeof rn.Alert?.alert !== "function") return undefined;
    return (...args) => rn.Alert.alert(...args);
  } catch {
    return undefined;
  }
}

/**
 * Creates the mobile [`HostUiBridge`] backed by React Native's `Alert` and `Linking` plus lazy
 * `expo-clipboard` loading. Native modules are resolved on demand so Node tests and non-UI shells
 * can import the microkernel without loading React Native globals.
 */
export function createMobileHostUi(options: CreateMobileHostUiOptions = {}): HostUiBridge {
  return {
    async confirm(confirmOptions: HostUiConfirmOptions): Promise<boolean> {
      const alert = options.alert !== undefined ? options.alert : await loadAlert();
      if (typeof alert !== "function") return false;
      return new Promise<boolean>((resolve) => {
        let settled = false;
        const finish = (value: boolean): void => {
          if (settled) return;
          settled = true;
          resolve(value);
        };
        try {
          alert(
            confirmOptions.title,
            confirmOptions.message,
            [
              { text: confirmOptions.cancelLabel ?? "Cancel", style: "cancel", onPress: () => finish(false) },
              {
                text: confirmOptions.confirmLabel ?? "Confirm",
                style: confirmOptions.destructive ? "destructive" : "default",
                onPress: () => finish(true),
              },
            ],
            { cancelable: true, onDismiss: () => finish(false) },
          );
        } catch {
          finish(false);
        }
      });
    },

    notify(notice: HostUiNotifyOptions): void {
      if (options.notify !== undefined) {
        options.notify(notice);
        return;
      }
      if (options.alert !== undefined) {
        if (typeof options.alert === "function") options.alert(notice.title, notice.body);
        return;
      }
      loadAlert()
        .then((alert) => {
          if (typeof alert === "function") alert(notice.title, notice.body);
        })
        .catch(() => undefined);
    },

    async copyText(text: string): Promise<boolean> {
      if (options.copyText !== undefined) {
        try {
          return await options.copyText(text);
        } catch {
          return false;
        }
      }
      try {
        const clipboard = await import("expo-clipboard");
        if (typeof clipboard.setStringAsync !== "function") return false;
        const result = await clipboard.setStringAsync(text);
        return result !== false;
      } catch {
        return false;
      }
    },

    async openExternal(url: string): Promise<boolean> {
      if (options.openExternal !== undefined) {
        try {
          return await options.openExternal(url);
        } catch {
          return false;
        }
      }
      try {
        const rn = await import("react-native");
        if (typeof rn.Linking?.openURL !== "function") return false;
        await rn.Linking.openURL(url);
        return true;
      } catch {
        return false;
      }
    },
  };
}
