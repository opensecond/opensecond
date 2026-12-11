/** The prefix every setting had before the rename (Emberhut is now OpenSecond). */
export const LEGACY_ENV_PREFIX = "EMBERHUT_";
/** The prefix every setting has now. */
export const ENV_PREFIX = "OPENSECOND_";

/** A variable set under its old name only, copied to its new one. */
export interface AdoptedEnv {
  legacy: string;
  current: string;
}

/**
 * Copies every `EMBERHUT_<rest>` in `env` to `OPENSECOND_<rest>` when that one is unset, so a shell profile or launch
 * agent from before the rename keeps working; the new name always wins, and the old one stays (a child process from
 * before the rename may read it). Returns what it copied, sorted by name. The Rust binaries do the same
 * (crates/opensecond-env).
 */
export function adoptLegacyEnv(env: Record<string, string | undefined>): AdoptedEnv[] {
  const adopted: AdoptedEnv[] = [];
  for (const [legacy, value] of Object.entries(env)) {
    if (!legacy.startsWith(LEGACY_ENV_PREFIX) || legacy.length === LEGACY_ENV_PREFIX.length || value === undefined) continue;
    const current = `${ENV_PREFIX}${legacy.slice(LEGACY_ENV_PREFIX.length)}`;
    if (current in env && env[current] !== undefined) continue;
    env[current] = value;
    adopted.push({ legacy, current });
  }
  return adopted.sort((a, b) => (a.legacy < b.legacy ? -1 : a.legacy > b.legacy ? 1 : 0));
}

/** The one deprecation line for what `adoptLegacyEnv` copied, or null when it copied nothing. */
export function legacyEnvWarning(adopted: readonly AdoptedEnv[]): string | null {
  if (adopted.length === 0) return null;
  const names = adopted.map((each) => `${each.legacy} -> ${each.current}`).join(", ");
  return `EMBERHUT_* environment variables are deprecated since the rename to OpenSecond; read them under their new names for now, rename them: ${names}`;
}
