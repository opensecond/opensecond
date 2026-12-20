import { LINK_SCHEME } from "@/api";

/** A shared teammate's slug: lowercase letters, digits and single dashes, up to 64. */
const SLUG = /^[a-z0-9](?:[a-z0-9]|-(?=[a-z0-9])){0,63}$/;

/** The path an app link to a shared teammate opens (`opensecond://import/teammate/<slug>`). */
export const TEAMMATE_IMPORT_PATH = "import/teammate/:slug";

/** A clean slug, or null: case and the space around it don't matter, anything else does. */
export function teammateSlug(raw: string | null | undefined): string | null {
  if (typeof raw !== "string") return null;
  let slug = raw.trim();
  try {
    slug = decodeURIComponent(slug);
  } catch {
    return null;
  }
  slug = slug.toLowerCase();
  return SLUG.test(slug) ? slug : null;
}

/**
 * The teammate a link or a pasted line shares: `opensecond://import/teammate/<slug>` as a link opens it, and
 * `opensecond:teammate/<slug>` as people paste it; null for anything else (another link, a slug alone, a bad slug).
 */
export function teammateImportSlug(text: string | null | undefined): string | null {
  if (typeof text !== "string") return null;
  const line = text.trim();
  const scheme = LINK_SCHEME.replace(/:\/\/$/, "");
  const lower = line.toLowerCase();
  const forms = [`${scheme}://import/teammate/`, `${scheme}:teammate/`, `${scheme}://teammate/`];
  const form = forms.find((f) => lower.startsWith(f));
  if (!form) return null;
  const rest = line
    .slice(form.length)
    .replace(/[?#].*$/, "")
    .replace(/\/+$/, "");
  return rest.includes("/") ? null : teammateSlug(rest);
}

/** The app link to share a teammate by. */
export const teammateLinkFor = (slug: string): string => `${LINK_SCHEME}import/teammate/${slug}`;
