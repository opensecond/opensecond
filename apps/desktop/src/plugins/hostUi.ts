import type { HostUiBridge, HostUiConfirmOptions, HostUiNotifyOptions, HostUiTone } from "@opensecond/client-kernel";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { emitDesktopToast, registerDesktopToastSink, type DesktopToastInput, type DesktopToastSink } from "./desktopToastSink.ts";

export { registerDesktopToastSink, type DesktopToastInput, type DesktopToastSink };

export interface CreateDesktopHostUiOptions {
  readonly confirm?: (options: HostUiConfirmOptions) => boolean | Promise<boolean>;
  readonly notify?: DesktopToastSink;
  readonly copyText?: (text: string) => boolean | Promise<boolean>;
  readonly openExternal?: (url: string) => boolean | Promise<boolean>;
}

const HOST_UI_TONE_MAP: Readonly<Record<HostUiTone, NonNullable<DesktopToastInput["tone"]>>> = {
  neutral: "info",
  success: "success",
  warn: "warn",
  danger: "danger",
};

function formatConfirmMessage(options: HostUiConfirmOptions): string {
  return options.message ? `${options.title}\n\n${options.message}` : options.title;
}

/** Creates a Desktop `HostUiBridge` backed by the toast sink, window confirmation, clipboard, and external shell bridge. */
export function createDesktopHostUi(options: CreateDesktopHostUiOptions = {}): HostUiBridge {
  const notifySink = options.notify ?? emitDesktopToast;

  return {
    async confirm(input: HostUiConfirmOptions): Promise<boolean> {
      try {
        if (options.confirm) {
          return Boolean(await options.confirm(input));
        }
        if (typeof window !== "undefined" && typeof window.confirm === "function") {
          return window.confirm(formatConfirmMessage(input));
        }
        return false;
      } catch {
        return false;
      }
    },

    notify(input: HostUiNotifyOptions): void {
      notifySink({
        title: input.title,
        ...(input.body !== undefined ? { description: input.body } : {}),
        tone: input.tone ? HOST_UI_TONE_MAP[input.tone] : "info",
        ...(input.durationMs !== undefined ? { durationMs: input.durationMs } : {}),
      });
    },

    async copyText(text: string): Promise<boolean> {
      try {
        if (options.copyText) {
          return Boolean(await options.copyText(text));
        }
        if (typeof navigator === "undefined" || typeof navigator.clipboard?.writeText !== "function") {
          return false;
        }
        await navigator.clipboard.writeText(text);
        return true;
      } catch {
        return false;
      }
    },

    async openExternal(url: string): Promise<boolean> {
      try {
        if (options.openExternal) {
          return Boolean(await options.openExternal(url));
        }
        const bridgeOpen = getDesktopBridge()?.shell?.openExternal;
        if (typeof bridgeOpen === "function") {
          return Boolean(await bridgeOpen(url));
        }
        if (typeof window !== "undefined" && typeof window.open === "function") {
          const parsed = new URL(url);
          if (parsed.protocol !== "https:" && parsed.protocol !== "http:" && parsed.protocol !== "mailto:") {
            return false;
          }
          window.open(parsed.toString(), "_blank", "noopener,noreferrer");
          return true;
        }
        return false;
      } catch {
        return false;
      }
    },
  };
}
