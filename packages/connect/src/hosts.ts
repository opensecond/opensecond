import { toAsciiHost } from "./tr46Bridge";

export type HostScheme = "http" | "https" | "ws" | "wss" | null;

export interface ParsedNormalHost {
  /** Normalized host part without port (`example.com`, `192.0.2.1`, `[2001:db8::1]`). */
  host: string;
  /** Port if explicit and non-default, otherwise `null`. */
  port: number | null;
  /** Canonical formatted `host` or `host:port` string. */
  normalized: string;
  /** Host classification. */
  kind: "dns" | "ipv4" | "ipv6";
}

export interface ParsedRelayUrl {
  /** WebSocket or HTTPS URL scheme (`wss` or `https`). */
  scheme: "wss" | "https";
  /** Normalized relay domain (no port, STD3 DNS, <= 220 chars) or host:port when custom port is present. */
  host: string;
  /** Strict relay domain without port. */
  relayDomain: string;
  /** 32-char lowercase base32 machine id from `/v1/sealed/<machine-id>`. */
  machineId: string;
  /** Canonical URL string. */
  url: string;
}

export interface RouteAddress {
  scheme: "http" | "https";
  /** Whether the host is an IP address (an address route can only be one). */
  isAddress: boolean;
  /** The host as a probe names it: the port only when it isn't the scheme's default. */
  host: string;
  /** The address and port, as a probe's `local` names them; null for a name. */
  socket: string | null;
}

const DNS_LABEL_RE = /^[a-z0-9_]([a-z0-9_-]{0,61}[a-z0-9_])?$/;
const NUMBER_LABEL_RE = /^([0-9]+|0[xX][0-9a-fA-F]*)$/;
const STRICT_PORT_RE = /^[0-9]+$/;
const IPV4_OCTET_RE = /^(0|[1-9][0-9]{0,2})$/;
// Disallow WHATWG forbidden host code points before calling IDNA.
const FORBIDDEN_HOST_PUNCT = new Set("!\"#$%&'()*+,/:;<=>?@[\\]^`{|}~");

function hasForbiddenHostChar(text: string): boolean {
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    if (code <= 0x20 || code === 0x7f || FORBIDDEN_HOST_PUNCT.has(text[i]!)) {
      return true;
    }
  }
  return false;
}

function hasControlOrAuthorityChar(text: string): boolean {
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    if (code <= 0x20 || code === 0x7f) return true;
    const ch = text[i]!;
    if (ch === "@" || ch === "/" || ch === "?" || ch === "#" || ch === "\\") return true;
  }
  return false;
}

function defaultPortForScheme(scheme: HostScheme): number | null {
  if (scheme === "http" || scheme === "ws") return 80;
  if (scheme === "https" || scheme === "wss") return 443;
  return null;
}

/** Whether `text` is a strict dotted-decimal IPv4 address (no leading zeros, octets 0..255). */
export function isIpv4(text: string): boolean {
  const parts = text.split(".");
  if (parts.length !== 4) return false;
  for (const part of parts) {
    if (!IPV4_OCTET_RE.test(part)) return false;
    const value = Number(part);
    if (!Number.isInteger(value) || value < 0 || value > 255) return false;
  }
  return true;
}

function parseIpv4Bytes(text: string): number[] | null {
  if (!isIpv4(text)) return null;
  return text.split(".").map((p) => Number(p));
}

/**
 * Parses an unbracketed IPv6 literal into eight 16-bit groups, returning `null` if malformed.
 * Rejects zone identifiers (`%`). Accepts embedded dotted-decimal IPv4 in the final 32 bits.
 */
export function parseIpv6(text: string): number[] | null {
  if (text.length === 0 || text.includes("%")) return null;
  const doubleColonIndex = text.indexOf("::");
  if (doubleColonIndex !== -1 && text.indexOf("::", doubleColonIndex + 2) !== -1) {
    return null;
  }

  let headParts: string[] = [];
  let tailParts: string[] = [];
  if (doubleColonIndex !== -1) {
    const headRaw = text.slice(0, doubleColonIndex);
    const tailRaw = text.slice(doubleColonIndex + 2);
    headParts = headRaw === "" ? [] : headRaw.split(":");
    tailParts = tailRaw === "" ? [] : tailRaw.split(":");
  } else {
    headParts = text.split(":");
  }

  const expandParts = (parts: string[], allowEmbeddedIpv4: boolean): number[] | null => {
    const out: number[] = [];
    for (let i = 0; i < parts.length; i += 1) {
      const part = parts[i]!;
      if (part.includes(".")) {
        if (!allowEmbeddedIpv4 || i !== parts.length - 1) return null;
        const v4 = parseIpv4Bytes(part);
        if (!v4) return null;
        out.push((v4[0]! << 8) | v4[1]!, (v4[2]! << 8) | v4[3]!);
      } else {
        if (!/^[0-9a-fA-F]{1,4}$/.test(part)) return null;
        out.push(Number.parseInt(part, 16));
      }
    }
    return out;
  };

  if (doubleColonIndex !== -1) {
    const head = expandParts(headParts, tailParts.length === 0);
    const tail = expandParts(tailParts, true);
    if (!head || !tail) return null;
    const missing = 8 - (head.length + tail.length);
    if (missing < 1) return null;
    return [...head, ...new Array<number>(missing).fill(0), ...tail];
  }

  const groups = expandParts(headParts, true);
  if (!groups || groups.length !== 8) return null;
  return groups;
}

function isIpv4MappedGroups(groups: readonly number[]): boolean {
  return (
    groups.length === 8 &&
    groups[0] === 0 &&
    groups[1] === 0 &&
    groups[2] === 0 &&
    groups[3] === 0 &&
    groups[4] === 0 &&
    groups[5] === 0xffff
  );
}

/** Formats eight 16-bit groups into canonical lowercase RFC 5952 IPv6 text (unbracketed). */
export function formatIpv6(groups: readonly number[]): string {
  if (groups.length !== 8) {
    throw new Error(`IPv6 address must have 8 groups, got ${groups.length}`);
  }
  let bestStart = -1;
  let bestLen = 0;
  let curStart = -1;
  let curLen = 0;
  for (let i = 0; i < 8; i += 1) {
    if (groups[i] === 0) {
      if (curStart === -1) {
        curStart = i;
        curLen = 1;
      } else {
        curLen += 1;
      }
      if (curLen > bestLen) {
        bestStart = curStart;
        bestLen = curLen;
      }
    } else {
      curStart = -1;
      curLen = 0;
    }
  }
  if (bestLen < 2) bestStart = -1;

  const text = (part: readonly number[]) => part.map((group) => group.toString(16)).join(":");
  if (bestStart < 0) return text(groups);
  return `${text(groups.slice(0, bestStart))}::${text(groups.slice(bestStart + bestLen))}`;
}

function parsePort(portText: string): number | null {
  if (!STRICT_PORT_RE.test(portText)) return null;
  const port = Number(portText);
  if (!Number.isInteger(port) || port < 1 || port > 65535) return null;
  return port;
}

function normalizeDnsName(rawHost: string): string | null {
  if (rawHost.length === 0 || rawHost.startsWith(".") || rawHost.endsWith(".") || rawHost.includes("..")) {
    return null;
  }
  if (hasForbiddenHostChar(rawHost)) {
    return null;
  }
  // tr46.toASCII checks hyphen rules, bidi, joiners, punycode validity, and label/domain lengths.
  // STD3 ASCII rules are disabled here so underscores (`_`) remain allowed in local DNS/container names.
  const ascii = toAsciiHost(rawHost, {
    useSTD3ASCIIRules: false,
    checkHyphens: true,
    checkBidi: true,
    checkJoiners: true,
    verifyDNSLength: true,
  });
  if (ascii === null || ascii.length === 0 || ascii.length > 253 || ascii.endsWith(".") || ascii.startsWith(".")) {
    return null;
  }
  if (isIpv4(ascii)) {
    return ascii;
  }
  const labels = ascii.split(".");
  for (const label of labels) {
    if (!DNS_LABEL_RE.test(label)) return null;
    if (!label.startsWith("xn--") && label.length >= 4 && label[2] === "-" && label[3] === "-") {
      return null;
    }
  }
  const last = labels[labels.length - 1]!;
  if (NUMBER_LABEL_RE.test(last)) {
    return null;
  }
  return ascii;
}

/**
 * Normalizes a host (or `host:port`) according to the contract rules in `docs/api.md`,
 * returning `null` if invalid.
 */
export function normalizeHost(raw: string, scheme: HostScheme = null): ParsedNormalHost | null {
  if (raw.length === 0 || hasControlOrAuthorityChar(raw)) {
    return null;
  }

  let hostPart: string;
  let port: number | null = null;

  if (raw.startsWith("[")) {
    const closeIdx = raw.indexOf("]");
    if (closeIdx === -1) return null;
    const inner = raw.slice(1, closeIdx);
    const rest = raw.slice(closeIdx + 1);
    if (rest.length > 0) {
      if (!rest.startsWith(":")) return null;
      port = parsePort(rest.slice(1));
      if (port === null) return null;
    }
    const groups = parseIpv6(inner);
    if (!groups || isIpv4MappedGroups(groups)) return null;
    hostPart = `[${formatIpv6(groups)}]`;
    const effectivePort = port !== null && port !== defaultPortForScheme(scheme) ? port : null;
    const normalized = effectivePort !== null ? `${hostPart}:${effectivePort}` : hostPart;
    return { host: hostPart, port: effectivePort, normalized, kind: "ipv6" };
  }

  const colonIdx = raw.indexOf(":");
  let rawHost = raw;
  if (colonIdx !== -1) {
    if (raw.indexOf(":", colonIdx + 1) !== -1) return null;
    rawHost = raw.slice(0, colonIdx);
    port = parsePort(raw.slice(colonIdx + 1));
    if (port === null) return null;
  }

  const defaultPort = defaultPortForScheme(scheme);
  const effectivePort = port !== null && port !== defaultPort ? port : null;

  if (isIpv4(rawHost)) {
    const normalized = effectivePort !== null ? `${rawHost}:${effectivePort}` : rawHost;
    return { host: rawHost, port: effectivePort, normalized, kind: "ipv4" };
  }

  const dnsOrV4 = normalizeDnsName(rawHost);
  if (dnsOrV4 === null) return null;
  const kind = isIpv4(dnsOrV4) ? "ipv4" : "dns";
  const normalized = effectivePort !== null ? `${dnsOrV4}:${effectivePort}` : dnsOrV4;
  return { host: dnsOrV4, port: effectivePort, normalized, kind };
}

/** Parses `raw` only if it is already in canonical normal form for `scheme`. */
export function parseNormalHost(raw: string, scheme: HostScheme = null): ParsedNormalHost | null {
  const parsed = normalizeHost(raw, scheme);
  if (!parsed || parsed.normalized !== raw) return null;
  return parsed;
}

/** Returns whether `raw` is already in canonical normal form for `scheme`. */
export function isNormalHost(raw: string, scheme: HostScheme = null): boolean {
  return parseNormalHost(raw, scheme) !== null;
}

/**
 * Normalizes a socket address (`a.b.c.d:port` or `[v6]:port`), converting IPv4-mapped IPv6
 * (`::ffff:a.b.c.d`) to IPv4 and omitting zone ids.
 */
export function normalizeSocketAddress(raw: string): string | null {
  if (raw.length === 0 || hasControlOrAuthorityChar(raw)) return null;
  if (raw.startsWith("[")) {
    const closeIdx = raw.indexOf("]");
    if (closeIdx === -1) return null;
    const inner = raw.slice(1, closeIdx);
    const rest = raw.slice(closeIdx + 1);
    if (!rest.startsWith(":")) return null;
    const port = parsePort(rest.slice(1));
    if (port === null) return null;
    if (!STRICT_PORT_RE.test(rest.slice(1)) || rest.slice(1).startsWith("0")) return null;
    const groups = parseIpv6(inner);
    if (!groups) return null;
    if (isIpv4MappedGroups(groups)) {
      const a = (groups[6]! >>> 8) & 0xff;
      const b = groups[6]! & 0xff;
      const c = (groups[7]! >>> 8) & 0xff;
      const d = groups[7]! & 0xff;
      return `${a}.${b}.${c}.${d}:${port}`;
    }
    return `[${formatIpv6(groups)}]:${port}`;
  }
  const colonIdx = raw.indexOf(":");
  if (colonIdx <= 0 || raw.indexOf(":", colonIdx + 1) !== -1) return null;
  const ip = raw.slice(0, colonIdx);
  const portText = raw.slice(colonIdx + 1);
  if (!isIpv4(ip) || portText.startsWith("0")) return null;
  const port = parsePort(portText);
  if (port === null) return null;
  return `${ip}:${port}`;
}

/** Whether `raw` is already a canonical normal socket address (`a.b.c.d:port` or `[v6]:port`). */
export function isNormalSocketAddress(raw: string): boolean {
  return normalizeSocketAddress(raw) === raw;
}

/** Normalizes a relay domain: strict STD3 ASCII DNS name, no port, no `_`, at most 220 chars. */
export function normalizeRelayDomain(raw: string): string | null {
  const parsed = normalizeHost(raw, null);
  if (!parsed || parsed.port !== null || parsed.kind !== "dns") return null;
  if (parsed.host.includes("_") || parsed.host.length > 220) return null;
  return parsed.host;
}

/** Returns `raw` if it is already a valid canonical relay domain, else `null`. */
export function parseNormalRelayDomain(raw: string): string | null {
  const normal = normalizeRelayDomain(raw);
  return normal === raw ? normal : null;
}

const MACHINE_ID_RE = /^[a-z2-7]{32}$/;

/** Parses a sealed relay route URL (`wss://<host>/v1/sealed/<machine-id>` or `https://...`). */
export function parseRelayUrl(rawUrl: string): ParsedRelayUrl | null {
  let scheme: "wss" | "https";
  let rest: string;
  if (rawUrl.startsWith("wss://")) {
    scheme = "wss";
    rest = rawUrl.slice("wss://".length);
  } else if (rawUrl.startsWith("https://")) {
    scheme = "https";
    rest = rawUrl.slice("https://".length);
  } else {
    return null;
  }

  const slashIdx = rest.indexOf("/");
  if (slashIdx === -1) return null;
  const authority = rest.slice(0, slashIdx);
  const path = rest.slice(slashIdx);
  if (path.includes("?") || path.includes("#")) return null;
  if (!path.startsWith("/v1/sealed/")) return null;
  const machineId = path.slice("/v1/sealed/".length);
  if (!MACHINE_ID_RE.test(machineId)) return null;

  const hostInfo = parseNormalHost(authority, scheme);
  if (!hostInfo || hostInfo.kind !== "dns" || hostInfo.host.includes("_") || hostInfo.host.length > 220) {
    return null;
  }
  return {
    scheme,
    host: hostInfo.normalized,
    relayDomain: hostInfo.host,
    machineId,
    url: `${scheme}://${hostInfo.normalized}/v1/sealed/${machineId}`,
  };
}

/** Converts a regional gateway base URL (`https://<host>[:port]`) or relay URL into a canonical `wss://<host>[:port]/v1/sealed/<machine-id>` URL. */
export function gatewayBaseToRelayUrl(gatewayUrl: string, machineId: string): string | null {
  const trimmed = gatewayUrl.trim();
  if (!trimmed || !MACHINE_ID_RE.test(machineId)) return null;
  const direct = parseRelayUrl(trimmed);
  if (direct && direct.machineId === machineId) {
    return direct.scheme === "https" ? `wss://${direct.host}/v1/sealed/${direct.machineId}` : direct.url;
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }
  if (parsed.protocol !== "https:" && parsed.protocol !== "wss:") return null;
  if (parsed.username || parsed.password || parsed.search || parsed.hash) return null;
  if (parsed.pathname !== "" && parsed.pathname !== "/") return null;
  const canonical = parseRelayUrl(`wss://${parsed.host}/v1/sealed/${machineId}`);
  return canonical ? canonical.url : null;
}

/** Picks the preferred relay URL for a Directory machine entry: `gatewayUrl` first, then `relayUrl`, then `fallbackRelayDomain`. */
export function resolveMachineRelayUrl(
  machine: { id: string; relayUrl?: string | null; gatewayUrl?: string | null },
  fallbackRelayDomain?: string | null,
): string {
  if (typeof machine.gatewayUrl === "string" && machine.gatewayUrl.trim()) {
    const regional = gatewayBaseToRelayUrl(machine.gatewayUrl, machine.id);
    if (regional) return regional;
  }
  if (typeof machine.relayUrl === "string" && machine.relayUrl.trim()) {
    return machine.relayUrl.trim();
  }
  if (typeof fallbackRelayDomain === "string" && fallbackRelayDomain.trim()) {
    const domain = fallbackRelayDomain
      .trim()
      .replace(/^https?:\/\//i, "")
      .replace(/\/+$/, "");
    return gatewayBaseToRelayUrl(`https://${domain}`, machine.id) ?? "";
  }
  return "";
}

/** Reads an http(s) URL's scheme, host and port into the normal form; null when it isn't such a URL. */
export function routeAddress(url: string): RouteAddress | null {
  const match = /^(https?):\/\/(\[[^\]]*\]|[^/:?#[\]@]+)(?::(\d+))?(?:[/?#].*)?$/i.exec(url);
  if (!match) return null;
  const scheme = match[1]!.toLowerCase() as "http" | "https";
  const defaultPort = scheme === "https" ? 443 : 80;
  const port = match[3] === undefined ? defaultPort : Number(match[3]);
  if (!Number.isInteger(port) || port < 1 || port > 65_535) return null;
  const rawHost = match[2]!;
  if (rawHost.startsWith("[")) {
    const groups = parseIpv6(rawHost.slice(1, -1));
    if (groups === null || isIpv4MappedGroups(groups)) return null;
    const host = `[${formatIpv6(groups)}]`;
    return {
      scheme,
      isAddress: true,
      host: port === defaultPort ? host : `${host}:${port}`,
      socket: `${host}:${port}`,
    };
  }
  const parsed = normalizeHost(rawHost.toLowerCase(), null);
  if (!parsed || parsed.normalized !== rawHost.toLowerCase()) return null;
  const isAddress = parsed.kind === "ipv4";
  return {
    scheme,
    isAddress,
    host: port === defaultPort ? parsed.host : `${parsed.host}:${port}`,
    socket: isAddress ? `${parsed.host}:${port}` : null,
  };
}
