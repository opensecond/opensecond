// Imported first by main.ts, so it runs before any other module of the main process reads a setting: an EMBERHUT_*
// variable from before the rename is read as its OPENSECOND_* name (legacyEnv.ts), and the sidecar it starts inherits it.
import { adoptLegacyEnv, legacyEnvWarning } from "./legacyEnv.ts";

const warning = legacyEnvWarning(adoptLegacyEnv(process.env));
if (warning) process.stderr.write(`[opensecond] ${warning}\n`);
