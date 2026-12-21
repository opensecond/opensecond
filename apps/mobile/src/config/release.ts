// Release build numbers and versions (docs/releasing.md). Release builds pass OPENSECOND_BUILD and OPENSECOND_VERSION
// from `cargo xtask release android` / `release ios`: the git tag's (shared, or the phones' own), or given apart, so the
// build need not be the version's own number. Local development builds omit them and fall back to the constants below.
//
// Dependency-free, so `app.config.ts` can load it directly under Node's TypeScript stripping.

/** Fallback Android versionCode for local development builds when OPENSECOND_BUILD is unset. */
export const DEFAULT_ANDROID_BUILD_NUMBER = 5;

/** Fallback iOS CFBundleVersion for local development builds when OPENSECOND_BUILD is unset. */
export const DEFAULT_IOS_BUILD_NUMBER = 9;

/** Fallback app version for local development builds when OPENSECOND_VERSION is unset. */
export const DEFAULT_VERSION = "0.1.0";

/** Google Play rejects versionCode values above 2,100,000,000. */
export const MAX_BUILD_NUMBER = 2_100_000_000;

const MAX_MAJOR = 255;
const MAX_MINOR_OR_PATCH = 99;
const MAX_PRERELEASE = 32;

const POSITIVE_INT = /^[1-9]\d*$/;
const RELEASE_VERSION = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-(alpha|beta|rc)\.(0|[1-9]\d*))?$/;

/** Build-time environment variables controlling the mobile version and build number. */
export interface ReleaseBuildEnv {
  OPENSECOND_BUILD?: string;
  OPENSECOND_VERSION?: string;
}

/** Resolved version and build numbers written into the Expo manifest and native projects. */
export interface ReleaseBuildConfig {
  /** Plain X.Y.Z marketing version (Apple CFBundleShortVersionString and Android versionName). */
  version: string;
  /** Full ADR 0032 release version (e.g. "0.1.0-alpha.6" or "0.1.0") when OPENSECOND_VERSION is set, else null. */
  fullVersion: string | null;
  /** Android versionCode (positive integer). */
  androidVersionCode: number;
  /** iOS CFBundleVersion (positive integer as string). */
  iosBuildNumber: string;
  /** True when OPENSECOND_BUILD came from the environment, false when using local development fallbacks. */
  fromEnv: boolean;
}

/**
 * Reads and validates OPENSECOND_BUILD and OPENSECOND_VERSION from `env`.
 * Uses local development fallbacks when unset or empty, and throws loudly on invalid values.
 */
export function readReleaseBuild(env: ReleaseBuildEnv): ReleaseBuildConfig {
  const build = parseBuildNumber(env.OPENSECOND_BUILD);
  const version = parseReleaseVersion(env.OPENSECOND_VERSION);

  return {
    version: version.short,
    fullVersion: version.full,
    androidVersionCode: build ?? DEFAULT_ANDROID_BUILD_NUMBER,
    iosBuildNumber: build === null ? String(DEFAULT_IOS_BUILD_NUMBER) : String(build),
    fromEnv: build !== null,
  };
}

function parseBuildNumber(raw: string | undefined): number | null {
  if (raw === undefined || raw === "") return null;
  if (!POSITIVE_INT.test(raw)) {
    throw new Error(
      `Invalid OPENSECOND_BUILD=${JSON.stringify(raw)}: expected a positive base-10 integer without leading zeros or whitespace (1..=${MAX_BUILD_NUMBER}).`,
    );
  }
  const parsed = Number(raw);
  if (!Number.isSafeInteger(parsed) || parsed < 1 || parsed > MAX_BUILD_NUMBER) {
    throw new Error(`Invalid OPENSECOND_BUILD=${JSON.stringify(raw)}: expected an integer in 1..=${MAX_BUILD_NUMBER}.`);
  }
  return parsed;
}

function parseReleaseVersion(raw: string | undefined): { short: string; full: string | null } {
  if (raw === undefined || raw === "") {
    return { short: DEFAULT_VERSION, full: null };
  }
  const match = RELEASE_VERSION.exec(raw);
  if (!match) {
    const hint = raw.startsWith("v") ? " (omit the leading 'v')" : "";
    throw new Error(
      `Invalid OPENSECOND_VERSION=${JSON.stringify(raw)}: expected X.Y.Z or X.Y.Z-(alpha|beta|rc).N without leading zeros or whitespace${hint}.`,
    );
  }
  const major = Number(match[1]);
  const minor = Number(match[2]);
  const patch = Number(match[3]);
  if (major > MAX_MAJOR) {
    throw new Error(`Invalid OPENSECOND_VERSION=${JSON.stringify(raw)}: major version must be at most ${MAX_MAJOR}.`);
  }
  if (minor > MAX_MINOR_OR_PATCH || patch > MAX_MINOR_OR_PATCH) {
    throw new Error(
      `Invalid OPENSECOND_VERSION=${JSON.stringify(raw)}: minor and patch versions must stay below 100 to preserve build ordering.`,
    );
  }
  if (match[5] !== undefined) {
    const pre = Number(match[5]);
    if (pre < 1 || pre > MAX_PRERELEASE) {
      throw new Error(`Invalid OPENSECOND_VERSION=${JSON.stringify(raw)}: pre-release number must be between 1 and ${MAX_PRERELEASE}.`);
    }
  }
  return { short: `${major}.${minor}.${patch}`, full: raw };
}
