// Imported first by main.tsx, before any store reads a saved setting: settings saved before the rename come back
// under their new keys (legacyStorage.ts).
import { migrateLegacyStorageKeys } from "./legacyStorage.ts";

migrateLegacyStorageKeys(typeof localStorage === "undefined" ? undefined : localStorage);
