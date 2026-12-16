// Download: picks the right installer for this visitor from the site's static release feed, for every download button
// ([data-dl-button], with its [data-dl-meta] line; [data-dl-plain] ones say only "Download for Mac/Windows/Linux"), the
// download card ([data-download]), and mobile beta links ([data-mobile-card]). Without JavaScript, or if the feed
// doesn't answer, the plain links in the page stay.
// Reads /releases/v1/index.json (and desktop SHA-256 feeds on the download page) from this site only (zero third-party
// API requests, zero cookies) and caches the result in sessionStorage for ten minutes.
const REPO = "opensecond/opensecond";
const FEED = "/releases/v1/index.json";
const RELEASES = `https://github.com/${REPO}/releases`;
const GUIDE = "/docs/install/";
const FROM_SOURCE = "/docs/contributing/";
export const ANDROID_BETA_URL = "https://play.google.com/apps/internaltest/4701039477728004495";
export const IOS_TESTFLIGHT_URL = "";
const IOS_NOTIFY = "mailto:hello@opensecond.ai?subject=OpenSecond%20iPhone%20TestFlight&body=Please%20send%20me%20the%20OpenSecond%20iPhone%20TestFlight%20link%20when%20it%20opens.";
// The Windows installer has no Authenticode signature yet, so SmartScreen warns. Flip this when it does.
const WINDOWS_SIGNED = false;
const CACHE = "opensecond-releases-v1";
const CACHE_MS = 10 * 60 * 1000;
const TIMEOUT_MS = 5000;

const DESKTOP_PREFIXES = ["OpenSecond-", "Emberhut-"];
const SERVER_PREFIXES = ["opensecond-server-", "emberhut-server-"];
const CLI_PREFIXES = ["opensecond-", "emberhut-"];

const DESKTOP = {
  mac: {
    label: "macOS (Apple Silicon)",
    shortLabel: "macOS",
    suffix: "-macos-arm64.dmg",
    fallbackSuffixes: ["-macos-universal.dmg", "-macos-x64.dmg"],
    note: "Apple Silicon (arm64) · macOS 13+",
  },
  macIntel: {
    label: "macOS (Intel)",
    shortLabel: "macOS",
    suffix: "-macos-x64.dmg",
    fallbackSuffixes: ["-macos-universal.dmg"],
    note: "Intel (x64) · macOS 13+",
  },
  windows: {
    label: "Windows",
    shortLabel: "Windows",
    suffix: "-windows-x64.exe",
    fallbackSuffixes: ["-windows-x64.msi"],
    note: "Windows 10 & 11 · x64",
  },
};

const SERVERS = [
  ["Linux x64", "-linux-x64.tar.gz"],
  ["Linux arm64", "-linux-arm64.tar.gz"],
  ["macOS universal", "-macos-universal.tar.gz"],
  ["Windows x64", "-windows-x64.zip"],
];

const safe = (url) => (typeof url === "string" && url.startsWith("https://github.com/") ? url : null);
const safePlay = (url) => (typeof url === "string" && url.startsWith("https://play.google.com/") ? url : null);
const safeTestFlight = (url) => (typeof url === "string" && url.startsWith("https://testflight.apple.com/") ? url : null);
const asset = (r, suffix, prefixes = DESKTOP_PREFIXES) => {
  const list = Array.isArray(prefixes) ? prefixes : [prefixes];
  for (const prefix of list) {
    const found = r?.assets?.find((a) => a.name?.startsWith(prefix) && a.name.endsWith(suffix));
    if (found) return found;
  }
  return null;
};
const byName = (r, name) => r?.assets?.find((a) => a.name === name && safe(a.browser_download_url)) || null;
const version = (r) => r.tag_name.replace(/^v/, "");

function findDesktopAsset(r, key) {
  const d = DESKTOP[key];
  if (!d) return null;
  for (const s of [d.suffix, ...(d.fallbackSuffixes || [])]) {
    const a = asset(r, s, DESKTOP_PREFIXES);
    if (a && safe(a.browser_download_url)) return a;
  }
  return null;
}

function findLinuxAsset(r, arch = "x64") {
  const appSuffixes = arch === "arm64"
    ? ["-linux-arm64.AppImage", "-linux-aarch64.AppImage"]
    : ["-linux-x64.AppImage", "-linux-x86_64.AppImage"];
  for (const s of appSuffixes) {
    const a = asset(r, s, DESKTOP_PREFIXES);
    if (a && safe(a.browser_download_url)) return { asset: a, isAppImage: true, arch };
  }
  const targetArch = arch === "arm64" ? "arm64" : "x64";
  const srv = asset(r, `-linux-${targetArch}.tar.gz`, SERVER_PREFIXES)
    || asset(r, "-linux-x64.tar.gz", SERVER_PREFIXES);
  if (srv && safe(srv.browser_download_url)) {
    const resolvedArch = srv.name.includes("-linux-arm64.") ? "arm64" : "x64";
    return { asset: srv, isAppImage: false, arch: resolvedArch };
  }
  return null;
}

/** The visitor's system: mac, windows, ios, android, linux or other. */
export function detectOs(nav = navigator) {
  const uadPlatform = nav.userAgentData?.platform || "";
  const ua = nav.userAgent || "";
  const plat = nav.platform || "";
  const touchMac = (s) => /mac/i.test(s) && nav.maxTouchPoints > 1;
  if (uadPlatform) {
    if (/android/i.test(uadPlatform)) return "android";
    if (/ios|iphone|ipad|ipod/i.test(uadPlatform)) return "ios";
    if (/mac/i.test(uadPlatform)) return touchMac(uadPlatform) ? "ios" : "mac";
    if (/win/i.test(uadPlatform)) return "windows";
    if (/linux|chrome ?os|cros/i.test(uadPlatform)) return "linux";
  }
  if (/android/i.test(ua)) return "android";
  if (/iphone|ipad|ipod/i.test(ua)) return "ios";
  if (/macintosh|mac os x/i.test(ua)) return nav.maxTouchPoints > 1 ? "ios" : "mac";
  if (/windows/i.test(ua)) return "windows";
  if (/linux|x11|chrome ?os|cros/i.test(ua)) return "linux";
  if (plat) {
    if (/iphone|ipad|ipod/i.test(plat)) return "ios";
    if (/mac/i.test(plat)) return nav.maxTouchPoints > 1 ? "ios" : "mac";
    if (/win/i.test(plat)) return "windows";
    if (/linux|cros/i.test(plat)) return "linux";
  }
  return "other";
}

const TAG = /^v?(\d+)\.(\d+)\.(\d+)(?:-(alpha|beta|rc)\.(\d+))?$/;
const STAGE_BASE = { alpha: 0, beta: 32, rc: 64 };

/** The visitor's CPU architecture: arm64 or x64. */
export async function detectArch(nav = navigator, os = detectOs(nav)) {
  try {
    const v = await nav.userAgentData?.getHighEntropyValues?.(["architecture", "bitness"]);
    if (/^arm/i.test(v?.architecture || "")) return "arm64";
    if (/^x86/i.test(v?.architecture || "")) return "x64";
  } catch { /* high-entropy hints not available */ }
  const hint = `${nav.userAgent || ""} ${nav.platform || ""}`;
  if (/aarch64|arm64|armv8/i.test(hint)) return "arm64";
  if (os !== "mac" && /x86_64|x64|amd64|win64|wow64/i.test(hint)) return "x64";
  if (os === "mac") {
    if (typeof document !== "undefined") {
      try {
        const gl = document.createElement("canvas").getContext("webgl");
        const ext = gl?.getExtension("WEBGL_debug_renderer_info");
        const renderer = (ext && gl.getParameter(ext.UNMASKED_RENDERER_WEBGL)) || gl?.getParameter(gl.RENDERER) || "";
        if (/apple m\d|apple gpu/i.test(renderer)) return "arm64";
        if (/\bintel\b|amd radeon|nvidia/i.test(renderer)) return "x64";
      } catch { /* ignore WebGL probe errors */ }
    }
    return "arm64";
  }
  return "x64";
}

/** Resolves the DESKTOP key from detected OS and architecture. */
export function resolveDesktopKey(os, arch = null) {
  if (os === "macIntel") return "macIntel";
  if (os === "mac") return arch === "x64" ? "macIntel" : "mac";
  if (os === "windows") return "windows";
  return null;
}

/** A tag's build number, the order the release pipeline uses: alpha.N, then beta.N, then rc.N, then the final. */
export function buildOf(tag) {
  const m = TAG.exec(tag || "");
  if (!m) return -1;
  const stage = m[4] ? STAGE_BASE[m[4]] + Number(m[5]) : 99;
  return Number(m[1]) * 1e6 + Number(m[2]) * 1e4 + Number(m[3]) * 100 + stage;
}

/** A release's stage from its tag's suffix: alpha, beta, rc or stable. */
export function stageOf(tag) {
  return TAG.exec(tag || "")?.[4] || "stable";
}

/** The newest release, and the newest stable one when the newest is a pre-release. */
export function choose(list) {
  const ok = (Array.isArray(list) ? list : []).filter((r) => r && !r.draft && buildOf(r.tag_name) >= 0)
    .sort((a, b) => buildOf(b.tag_name) - buildOf(a.tag_name));
  const newest = ok[0] || null;
  const isStable = (r) => !r.prerelease && stageOf(r.tag_name) === "stable";
  const stable = ok.find(isStable) || null;
  return { newest, stable: newest && !isStable(newest) ? stable : null };
}

async function fetchJson(url) {
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), TIMEOUT_MS);
  try {
    const res = await fetch(url, { signal: ctl.signal, headers: { Accept: "application/json" }, credentials: "omit" });
    if (!res.ok) throw new Error(`Feed answered ${res.status}`);
    return await res.json();
  } finally {
    clearTimeout(timer);
  }
}

function extractMobile(raw) {
  if (!raw || typeof raw !== "object") return {};
  const m = (raw.mobile && typeof raw.mobile === "object") ? raw.mobile : raw;
  const ios = safeTestFlight(m.ios_testflight_url || m.iosTestFlightUrl || m.testflight_url || m.iosTestflightUrl);
  const android = safePlay(m.android_beta_url || m.androidBetaUrl || m.android_testing_url);
  return {
    ...(ios ? { iosTestFlightUrl: ios } : {}),
    ...(android ? { androidBetaUrl: android } : {}),
  };
}

async function fetchPlatformChecksums(newest) {
  const out = {};
  if (!newest) return out;
  const st = stageOf(newest.tag_name);
  const channel = st === "alpha" ? "alpha" : st === "stable" ? "stable" : "beta";
  const results = await Promise.allSettled([
    fetchJson(`/releases/v1/macos/${channel}.json`),
    fetchJson(`/releases/v1/windows/${channel}.json`),
  ]);
  for (const res of results) {
    if (res.status !== "fulfilled") continue;
    const rels = Array.isArray(res.value?.releases) ? res.value.releases : [];
    for (const rel of rels) {
      for (const a of rel?.assets || []) {
        if (typeof a?.url === "string" && /^[0-9a-f]{64}$/i.test(a.sha256 || "")) {
          out[a.url] = a.sha256.toLowerCase();
        }
      }
    }
  }
  return out;
}

async function feedData({ withChecksums = false } = {}) {
  try {
    const hit = JSON.parse(sessionStorage.getItem(CACHE) || "null");
    if (hit && Date.now() - hit.at < CACHE_MS && Array.isArray(hit.list) && (!withChecksums || hit.withChecksums)) {
      return { list: hit.list, checksums: hit.checksums || {}, mobile: hit.mobile || {} };
    }
  } catch { /* storage blocked or bad JSON: ask again */ }

  const raw = await fetchJson(FEED);
  const items = Array.isArray(raw) ? raw : raw?.releases;
  if (!Array.isArray(items)) throw new Error("not a list");

  const checksums = {};
  const list = items.map((r) => ({
    tag_name: String(r.tag_name || ""),
    name: r.name,
    draft: !!r.draft,
    prerelease: !!r.prerelease,
    html_url: r.html_url,
    published_at: r.published_at,
    assets: (r.assets || []).map((a) => {
      const sha = typeof a.sha256 === "string" && /^[0-9a-f]{64}$/i.test(a.sha256) ? a.sha256.toLowerCase() : null;
      if (sha && typeof a.browser_download_url === "string") checksums[a.browser_download_url] = sha;
      return {
        name: String(a.name || ""),
        browser_download_url: a.browser_download_url,
        size: a.size,
        ...(sha ? { sha256: sha } : {}),
      };
    }),
  }));

  const mobile = extractMobile(raw);
  if (withChecksums) {
    const { newest } = choose(list);
    Object.assign(checksums, await fetchPlatformChecksums(newest));
  }

  try {
    sessionStorage.setItem(CACHE, JSON.stringify({ at: Date.now(), list, checksums, mobile, withChecksums }));
  } catch { /* storage unavailable */ }

  return { list, checksums, mobile };
}

// a small element builder: text children only, never HTML from the API
function h(tag, attrs = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) if (v != null && v !== false) el.setAttribute(k, v === true ? "" : v);
  for (const k of kids.flat()) if (k != null && k !== false) el.append(k);
  return el;
}

const arrow = () => h("span", { class: "arrow", "aria-hidden": "true" }, "→");
const mb = (bytes) => (bytes > 0 ? `${Math.max(1, Math.round(bytes / 1e6))} MB` : null);
const date = (iso) => {
  const d = new Date(iso);
  return isNaN(d) ? null : d.toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" });
};
const shaOf = (a, checksums) => (
  (a?.sha256 && /^[0-9a-f]{64}$/i.test(a.sha256) ? a.sha256.toLowerCase() : null)
  || checksums?.[a?.browser_download_url]
  || null
);
const targetHref = (id = "download") => {
  if (typeof document !== "undefined" && document.getElementById(id)) return `#${id}`;
  return id === "mobile" ? "/download/#mobile" : "/download/";
};

const STAGES = {
  alpha: { name: "Alpha", line: "Early and changing fast. Expect rough edges; your data stays on your own computer.", wait: "the beta" },
  beta: { name: "Beta", line: "Nearly there: some rough edges remain.", wait: "the finished version" },
  rc: { name: "Release candidate", line: "Nearly final: may still have rough edges.", wait: "the finished version" },
  stable: { name: "Stable", line: null, wait: "the finished version" },
};

function label(r) {
  const st = STAGES[stageOf(r.tag_name)];
  return h("div", { class: "dl-label" },
    h("p", { class: "dl-ver" }, h("span", { class: `badge ${st.line ? "soon" : "ok"}` }, `${st.name} · ${version(r)}`),
      date(r.published_at) && h("span", {}, `Published ${date(r.published_at)}`)),
    st.line && h("p", { class: "dl-honest" }, st.line));
}

function unsigned() {
  return WINDOWS_SIGNED ? null : h("p", { class: "dl-warn" }, "Not code-signed yet: Windows SmartScreen may warn. Choose More info → Run anyway. ",
    h("a", { href: `${GUIDE}#windows` }, "How to install on Windows"));
}

function copyShaButton(sha) {
  const btn = h("button", { type: "button", class: "dl-sha-copy" }, "Copy");
  btn.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(sha);
      btn.textContent = "Copied";
      btn.dataset.done = "";
    } catch {
      btn.textContent = "Select";
    }
    setTimeout(() => {
      delete btn.dataset.done;
      btn.textContent = "Copy";
    }, 1800);
  });
  return btn;
}

function shaRow(a, newest, checksums) {
  const sha = shaOf(a, checksums);
  const sums = byName(newest, "SHA256SUMS");
  const sig = byName(newest, "SHA256SUMS.minisig");
  if (sha) {
    return h("div", { class: "dl-sha" },
      h("span", { class: "dl-sha-lbl" }, "SHA-256"),
      h("code", { class: "dl-sha-val", title: sha }, sha),
      copyShaButton(sha),
      sums ? h("a", { class: "dl-sha-sum", href: sums.browser_download_url }, "SHA256SUMS") : null);
  }
  if (!sums && !sig) return null;
  return h("div", { class: "dl-sha is-links" },
    h("span", { class: "dl-sha-lbl" }, "Verify"),
    sums ? h("a", { href: sums.browser_download_url }, "SHA256SUMS") : null,
    sums && sig ? h("span", { "aria-hidden": "true" }, " · ") : null,
    sig ? h("a", { href: sig.browser_download_url }, "SHA256SUMS.minisig") : null);
}

function primaryDesktop(r, key, checksums) {
  const d = DESKTOP[key];
  const a = findDesktopAsset(r, key);
  if (!a || !d) return null;
  const altKey = key === "mac" ? "macIntel" : key === "macIntel" ? "mac" : null;
  const altAsset = altKey ? findDesktopAsset(r, altKey) : null;
  return h("div", { class: "dl-main" },
    h("div", { class: "ctas" }, h("a", { class: "cta-main", href: a.browser_download_url, "data-dl-primary": key }, `Download for ${d.label} `, arrow())),
    h("p", { class: "dl-note" }, [d.note, mb(a.size)].filter(Boolean).join(" · ")),
    altAsset ? h("p", { class: "dl-arch-switch" },
      key === "mac" ? "Using an Intel Mac? " : "Using Apple Silicon? ",
      h("a", { href: altAsset.browser_download_url, "data-dl-secondary": altKey },
        `Download ${DESKTOP[altKey].label}${mb(altAsset.size) ? ` (${mb(altAsset.size)})` : ""}`)) : null,
    shaRow(a, r, checksums),
    key === "windows" ? unsigned() : null);
}

function primaryLinux(r, arch, checksums) {
  const found = findLinuxAsset(r, arch || "x64");
  if (!found) return null;
  const a = found.asset;
  const archLabel = found.arch === "arm64" ? "ARM64 (arm64)" : "64-bit (x64)";
  const kindLabel = found.isAppImage ? "Linux AppImage" : "Linux Server";
  const btnText = found.isAppImage ? `Download for Linux (${found.arch})` : `Download Linux Server (${found.arch})`;
  const otherArch = found.arch === "arm64" ? "x64" : "arm64";
  const alt = findLinuxAsset(r, otherArch);
  return h("div", { class: "dl-main" },
    h("div", { class: "ctas" }, h("a", { class: "cta-main", href: a.browser_download_url, "data-dl-primary": "linux" }, `${btnText} `, arrow())),
    h("p", { class: "dl-note" }, [kindLabel, archLabel, mb(a.size)].filter(Boolean).join(" · ")),
    alt && alt.asset.name !== a.name ? h("p", { class: "dl-arch-switch" },
      `Need ${otherArch}? `,
      h("a", { href: alt.asset.browser_download_url }, `Download ${otherArch}${mb(alt.asset.size) ? ` (${mb(alt.asset.size)})` : ""}`)) : null,
    shaRow(a, r, checksums));
}

function clis(r) {
  const v = version(r);
  const items = [["Linux x64", "x64"], ["Linux arm64", "arm64"]]
    .map(([name, arch]) => [name, CLI_PREFIXES.map((p) => r.assets?.find((a) => a.name === `${p}${v}-linux-${arch}.tar.gz`)).find(Boolean)])
    .filter(([, a]) => a && safe(a.browser_download_url));
  if (!items.length) return null;
  return h("li", {}, "Command-line tool: ", ...items.flatMap(([name, a], i) => [i ? ", " : "", h("a", { href: a.browser_download_url }, name)]), ".");
}

function servers(r) {
  const items = SERVERS.map(([name, suffix]) => [name, asset(r, suffix, SERVER_PREFIXES)])
    .filter(([, a]) => a && safe(a.browser_download_url));
  if (!items.length) return null;
  return h("li", {}, "Standalone server (always-on computer): ", ...items.flatMap(([name, a], i) => [i ? ", " : "", h("a", { href: a.browser_download_url }, name)]), ".");
}

function platformRow(r, key, checksums) {
  const d = DESKTOP[key];
  const a = findDesktopAsset(r, key);
  if (!a || !d) return null;
  const sha = shaOf(a, checksums);
  return h("li", {},
    h("div", { class: "dl-all-row" },
      h("a", { href: a.browser_download_url, "data-dl-all-item": key }, d.label),
      h("small", {}, [d.note, mb(a.size)].filter(Boolean).join(" · "))),
    sha ? h("code", { class: "dl-all-sha" }, `SHA-256: ${sha}`) : null,
    key === "windows" && !WINDOWS_SIGNED ? h("small", { class: "dl-all-warn" }, "Not code-signed yet — choose More info → Run anyway on SmartScreen.") : null);
}

function allPlatforms(newest, stable, checksums, openByDefault = false) {
  const sums = byName(newest, "SHA256SUMS");
  const sig = byName(newest, "SHA256SUMS.minisig");
  const relUrl = safe(newest.html_url) || RELEASES;
  const list = h("ul", { class: "dl-all-list" },
    platformRow(newest, "mac", checksums),
    platformRow(newest, "macIntel", checksums),
    platformRow(newest, "windows", checksums),
    servers(newest),
    clis(newest),
    h("li", {}, "Build from source: ", h("a", { href: FROM_SOURCE }, "contributing guide"), "."),
    stable ? h("li", {}, "Prefer stable ", version(stable), "? ", h("a", { href: safe(stable.html_url) || RELEASES }, `OpenSecond ${version(stable)}`)) : null);

  return h("details", { class: "dl-all", ...(openByDefault ? { open: true } : {}) },
    h("summary", {}, "All platforms & SHA256SUMS"),
    h("div", { class: "dl-all-body" },
      list,
      h("div", { class: "dl-all-sums" },
        h("a", { href: sums ? sums.browser_download_url : relUrl }, "SHA256SUMS"),
        sig ? h("span", { "aria-hidden": "true" }, " · ") : null,
        sig ? h("a", { href: sig.browser_download_url }, "SHA256SUMS.minisig") : null,
        h("span", { "aria-hidden": "true" }, " · "),
        h("a", { href: targetHref("check-download") }, "Verify checksums"))));
}

function foot(r) {
  const stage = stageOf(r.tag_name);
  const name = stage === "stable" ? "" : `${STAGES[stage].name} `;
  return h("p", { class: "dl-links" },
    safe(r.html_url) ? h("a", { href: r.html_url }, `${name}release notes and all assets`) : h("a", { href: RELEASES }, "All releases"),
    h("span", { "aria-hidden": "true" }, " · "),
    h("a", { href: GUIDE }, stage === "stable" ? "Install guide" : `Installing the ${STAGES[stage].name.toLowerCase()}`));
}

/** What the download card shows for this OS/arch and release feed, or null to keep static HTML. */
export function render(list, os, arch = null, opts = {}) {
  const { checksums = {}, mobile = {} } = opts;
  const { newest, stable } = choose(list);
  const androidUrl = safePlay(mobile.androidBetaUrl) || ANDROID_BETA_URL;
  const iosUrl = safeTestFlight(mobile.iosTestFlightUrl) || safeTestFlight(IOS_TESTFLIGHT_URL);
  const phone = os === "ios" || os === "android";
  const phoneLine = h("p", { class: "dl-lede" }, "OpenSecond runs on your Mac, Windows PC, or Linux computer; the phone app pairs with it.");

  if (!newest) {
    return h("div", { class: "dl-body", "data-dl-state": "none" },
      h("p", { class: "dl-ver" }, h("span", { class: "badge soon" }, "Coming soon")),
      h("p", { class: "dl-title" }, "First alpha coming soon"),
      phone ? phoneLine : h("p", { class: "dl-lede" }, "The first alpha of the Mac and Windows app goes up here when it's ready."));
  }

  if (phone) {
    const action = os === "android"
      ? h("div", { class: "dl-main" },
          h("div", { class: "ctas" }, h("a", { class: "cta-main", href: androidUrl, target: "_blank", rel: "noopener noreferrer", "data-dl-primary": "android" }, "Join Android Testing Track ", arrow())),
          h("p", { class: "dl-note" }, "Google Play testing track · pairs with OpenSecond on your computer"))
      : iosUrl
        ? h("div", { class: "dl-main" },
            h("div", { class: "ctas" }, h("a", { class: "cta-main", href: iosUrl, target: "_blank", rel: "noopener noreferrer", "data-dl-primary": "ios" }, "Join iPhone TestFlight ", arrow())),
            h("p", { class: "dl-note" }, "Apple TestFlight · pairs with OpenSecond on your computer"))
        : h("div", { class: "dl-main" },
            h("p", { class: "dl-note" }, h("strong", {}, "iPhone TestFlight: "), "TestFlight public invite — coming soon. ", h("a", { href: IOS_NOTIFY }, "Get notified when it opens")));
    return h("div", { class: "dl-body", "data-dl-state": "phone" }, label(newest), action, phoneLine,
      allPlatforms(newest, stable, checksums), foot(newest));
  }

  const desktopKey = resolveDesktopKey(os, arch);
  if (desktopKey) {
    const main = primaryDesktop(newest, desktopKey, checksums);
    if (!main) return null;
    return h("div", { class: "dl-body", "data-dl-state": stageOf(newest.tag_name) }, label(newest), main,
      allPlatforms(newest, stable, checksums), foot(newest));
  }

  if (os === "linux") {
    const main = primaryLinux(newest, arch || "x64", checksums);
    return h("div", { class: "dl-body", "data-dl-state": "server" }, label(newest), main,
      h("p", { class: "dl-lede" }, "The desktop app is for Mac and Windows. On Linux, run the standalone local engine as a server (or build Desktop from source) and pair your devices with it."),
      allPlatforms(newest, stable, checksums), foot(newest));
  }

  return h("div", { class: "dl-body", "data-dl-state": "server" }, label(newest),
    h("div", { class: "dl-main" },
      h("div", { class: "ctas" }, h("a", { class: "cta-main", href: safe(newest.html_url) || RELEASES, "data-dl-primary": "other" }, "Choose Your Platform ", arrow())),
      h("p", { class: "dl-note" }, "Available for macOS (Apple Silicon & Intel), Windows, and Linux")),
    allPlatforms(newest, stable, checksums, true), foot(newest));
}

/** The main button for this visitor: its words and where it goes, or null to keep the page's own link. */
export function pick(list, os, arch = null) {
  const { newest } = choose(list);
  if (os === "ios" || os === "android") {
    return {
      kind: "phone",
      text: os === "android" ? "Get Android beta & Desktop" : "Get OpenSecond",
      short: "Get OpenSecond",
      shortLabel: null,
      href: "#mobile",
      local: true,
      targetId: "mobile",
    };
  }
  if (!newest) return null;
  const desktopKey = resolveDesktopKey(os, arch);
  if (desktopKey) {
    const a = findDesktopAsset(newest, desktopKey);
    return a ? {
      kind: desktopKey,
      text: `Download for ${DESKTOP[desktopKey].label}`,
      short: "Download",
      shortLabel: DESKTOP[desktopKey].shortLabel,
      href: a.browser_download_url,
    } : null;
  }
  if (os === "linux") {
    const found = findLinuxAsset(newest, arch || "x64");
    if (!found) return null;
    return {
      kind: "linux",
      text: found.isAppImage ? `Download for Linux (${found.arch})` : `Download Linux Server (${found.arch})`,
      short: "Download",
      shortLabel: "Linux",
      href: found.asset.browser_download_url,
      server: !found.isAppImage,
    };
  }
  return null;
}

/** When the feed doesn't answer or an asset is missing: clear platform words to the release page. */
export function fallback(os, newest = null, arch = null) {
  const href = (newest && safe(newest.html_url)) || RELEASES;
  const desktopKey = resolveDesktopKey(os, arch);
  if (desktopKey) {
    return {
      kind: desktopKey,
      text: `Download for ${DESKTOP[desktopKey].label}`,
      short: "Download",
      shortLabel: DESKTOP[desktopKey].shortLabel,
      href,
      fallback: true,
    };
  }
  if (os === "linux") return { kind: "linux", text: "Download for Linux", short: "Download", shortLabel: "Linux", href, fallback: true };
  if (os === "ios" || os === "android") return pick([], os);
  return null;
}

// The home page's buttons ([data-dl-button][data-dl-plain]) speak plainly: the everyday name of the visitor's system,
// with no chip, version or archive type.
const PLAIN = { mac: "Mac", macIntel: "Mac", windows: "Windows", linux: "Linux" };

/**
 * What a plain button says and where it goes for a pick: straight to the installer when there is one for this system,
 * or href null to keep the page's own link (/download/, which explains every platform). Null keeps the button as is.
 */
export function plain(p) {
  if (!p) return null;
  const name = PLAIN[p.kind];
  if (!name && p.kind !== "phone") return null;
  const href = p.local ? targetHref(p.targetId) : p.fallback || p.server ? null : p.href;
  return { text: name ? `Download for ${name}` : "Get OpenSecond", href };
}

function setButton(btn, p) {
  const compact = btn.hasAttribute("data-dl-compact");
  if (!p) return;
  if (btn.hasAttribute("data-dl-plain")) {
    const words = plain(p);
    if (!words) return;
    if (words.href) btn.href = words.href;
    btn.dataset.dlKind = p.kind;
    btn.replaceChildren(`${words.text} `, arrow());
    return;
  }
  btn.href = p.local ? targetHref(p.targetId) : p.href;
  btn.dataset.dlKind = p.kind;
  if (compact) {
    btn.replaceChildren(...[p.short, p.short === "Download" && p.shortLabel ? h("span", { class: "nav-long" }, `\u00a0for ${p.shortLabel}`) : null].filter(Boolean));
  } else {
    btn.replaceChildren(`${p.text} `, arrow());
  }
}

function setMeta(meta, newest, os, first) {
  const phone = (os === "ios" || os === "android") && first;
  const parts = [];
  if (newest) parts.push(h("span", { class: "dlb-ver" }, `${STAGES[stageOf(newest.tag_name)].name} · ${version(newest)}`));
  if (phone && os === "android") {
    parts.push(h("a", { href: ANDROID_BETA_URL, target: "_blank", rel: "noopener noreferrer" }, "Join Android testing track"));
  } else if (phone) {
    parts.push(h("a", { href: targetHref("mobile") }, "iPhone TestFlight info"));
  } else {
    parts.push(h("a", { href: targetHref("download") }, "All platforms & SHA256SUMS"));
  }
  meta.replaceChildren(...parts.flatMap((el, i) => (i ? [h("span", { "aria-hidden": "true" }, " · "), el] : [el])));
}

function mountCard(root, list, os, arch, opts) {
  const body = root.querySelector("[data-dl-body]");
  const view = body && render(list, os, arch, opts);
  if (!view) return;
  body.replaceChildren(view);
  root.dataset.dlReady = view.dataset.dlState;
}

function mountMobileCard(doc, mobile = {}) {
  const androidLink = doc.querySelector("[data-mobile-android]");
  const androidUrl = safePlay(mobile.androidBetaUrl) || ANDROID_BETA_URL;
  if (androidLink && androidUrl) androidLink.href = androidUrl;

  const iosSlot = doc.querySelector("[data-mobile-ios-slot]");
  const iosUrl = safeTestFlight(mobile.iosTestFlightUrl) || safeTestFlight(IOS_TESTFLIGHT_URL);
  if (iosSlot && iosUrl) {
    iosSlot.replaceChildren(
      h("a", { class: "mobile-btn", href: iosUrl, target: "_blank", rel: "noopener noreferrer" }, "Join iPhone TestFlight ", arrow()),
    );
  }
}

export async function mountAll(doc = document) {
  const buttons = [...doc.querySelectorAll("[data-dl-button]")];
  const metas = [...doc.querySelectorAll("[data-dl-meta]")];
  const cards = [...doc.querySelectorAll("[data-download]")];
  const hasMobileCard = !!doc.querySelector("[data-mobile-card]");
  if (!buttons.length && !cards.length && !hasMobileCard) return;

  const os = detectOs();
  const arch = os === "linux" || os === "mac" ? await detectArch(navigator, os) : "x64";
  const desktopKey = resolveDesktopKey(os, arch);

  let data;
  try {
    data = await feedData({ withChecksums: cards.length > 0 });
  } catch {
    for (const b of buttons) setButton(b, fallback(os, null, arch));
    metas.forEach((m, i) => setMeta(m, null, os, i === 0));
    mountMobileCard(doc, {});
    return;
  }

  const { list, checksums, mobile } = data;
  const { newest } = choose(list);
  const p = pick(list, os, arch) || (newest ? fallback(os, newest, arch) : { kind: "none", text: "Download OpenSecond", short: "Download", href: "#download", local: true });
  for (const b of buttons) setButton(b, p);
  metas.forEach((m, i) => setMeta(m, newest, os, i === 0));
  for (const c of cards) mountCard(c, list, os, arch, { checksums, mobile });
  mountMobileCard(doc, mobile);
  doc.documentElement.dataset.dlOs = desktopKey || os;
  doc.documentElement.dataset.dlArch = arch;
}

if (typeof document !== "undefined") mountAll();
