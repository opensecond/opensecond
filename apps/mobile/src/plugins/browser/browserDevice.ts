import AsyncStorage from "@react-native-async-storage/async-storage";
import { BROWSER_DEVICE_STORAGE_KEY, createBrowserDeviceIdResolver, type BrowserDeviceStorage } from "@opensecond/ext-browser/store";
import * as Crypto from "expo-crypto";
import { useEffect, useState } from "react";
import { inBackground } from "@/log";

const storage: BrowserDeviceStorage = {
  getItem: (key) => AsyncStorage.getItem(key),
  setItem: (key, value) => AsyncStorage.setItem(key, value),
};

/** This device's name for OpenSecond's browser: who took it over, so another of your devices can't drive at the same time. */
export const resolveBrowserDevice = createBrowserDeviceIdResolver(storage, () => Crypto.randomUUID(), BROWSER_DEVICE_STORAGE_KEY);

/** The same, for a screen: null until it's read (or when disabled). */
export function useBrowserDevice(enabled = true): string | null {
  const [device, setDevice] = useState<string | null>(null);
  useEffect(() => {
    if (!enabled) return;
    let live = true;
    inBackground(
      resolveBrowserDevice().then((id) => live && setDevice(id)),
      "browserDevice: resolveBrowserDevice",
    );
    return () => {
      live = false;
    };
  }, [enabled]);
  return enabled ? device : null;
}
