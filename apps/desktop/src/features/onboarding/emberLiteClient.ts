import type { ProviderRequest } from "@/api/types.ts";

export const DEFAULT_EMBER_LITE_URL = "https://lite.opensecond.ai/v1/chat/completions";
export const EMBER_LITE_MODEL = "ember-lite";
export const EMBER_LITE_NEAR_LIMIT_RATIO = 0.8;
const DEFAULT_TIMEOUT_MS = 30_000;

export interface EmberLiteUrls {
  chatCompletionsUrl: string;
  baseUrl: string;
  quotaUrl: string;
}

export type EmberLiteMessageRole = "system" | "user" | "assistant";

export interface EmberLiteChatMessage {
  role: EmberLiteMessageRole;
  content: string;
}

export interface EmberLiteChatCompletionRequest {
  messages: readonly EmberLiteChatMessage[];
  model?: string;
  temperature?: number;
  maxTokens?: number;
  signal?: AbortSignal;
}

export interface EmberLiteUsage {
  promptTokens: number;
  completionTokens: number;
  totalTokens: number;
}

export interface EmberLiteChatCompletionResponse {
  id: string;
  model: string;
  content: string;
  finishReason: string | null;
  usage: EmberLiteUsage | null;
}

export interface EmberLiteQuota {
  used: number;
  limit: number;
  remaining: number;
  usedRatio: number;
  resetsAt: string | null;
  tier: string | null;
  nearingLimit: boolean;
  exhausted: boolean;
}

export interface EmberLiteQuotaSummary {
  tone: "neutral" | "warn" | "danger";
  headline: string;
  nudge: string | null;
}

export interface EmberLiteClientOptions {
  endpointUrl?: string | null;
  getToken: () => Promise<string | null>;
  fetchImpl?: typeof fetch;
  timeoutMs?: number;
}

export class EmberLiteError extends Error {
  readonly status: number;
  readonly code: string | null;
  readonly retryAfterSec: number | null;
  readonly isAuthError: boolean;
  readonly isQuotaExhausted: boolean;

  constructor(
    message: string,
    options: {
      status: number;
      code?: string | null;
      retryAfterSec?: number | null;
      isAuthError?: boolean;
      isQuotaExhausted?: boolean;
    },
  ) {
    super(message);
    this.name = "EmberLiteError";
    this.status = options.status;
    this.code = options.code ?? null;
    this.retryAfterSec = options.retryAfterSec ?? null;
    this.isAuthError = Boolean(options.isAuthError);
    this.isQuotaExhausted = Boolean(options.isQuotaExhausted);
  }
}

function isLoopbackHost(hostname: string): boolean {
  const host = hostname.toLowerCase();
  return host === "127.0.0.1" || host === "localhost" || host === "::1" || host === "[::1]";
}

function readEnvLiteUrl(): string | undefined {
  if (typeof process !== "undefined" && process.env?.OPENSECOND_LITE_URL?.trim()) {
    return process.env.OPENSECOND_LITE_URL.trim();
  }
  const metaEnv = (import.meta as { env?: Record<string, string | undefined> }).env;
  const viteVal = metaEnv?.VITE_OPENSECOND_LITE_URL?.trim();
  return viteVal || undefined;
}

/**
 * Resolves `OPENSECOND_LITE_URL` (default `https://lite.opensecond.ai/v1/chat/completions`) into
 * canonical OpenAI-compatible `baseUrl`, `chatCompletionsUrl`, and `/v1/quota` URLs.
 */
export function resolveEmberLiteUrls(configuredUrl?: string | null): EmberLiteUrls {
  const candidate = configuredUrl?.trim() || readEnvLiteUrl() || DEFAULT_EMBER_LITE_URL;
  let parsed: URL;
  try {
    parsed = new URL(candidate);
  } catch {
    throw new EmberLiteError("Invalid OpenSecond Lite URL.", { status: 0, code: "invalid_url" });
  }
  if (parsed.username || parsed.password) {
    throw new EmberLiteError("OpenSecond Lite URL must not contain embedded credentials.", { status: 0, code: "invalid_url" });
  }
  const isHttps = parsed.protocol === "https:";
  const isLoopback = parsed.protocol === "http:" && isLoopbackHost(parsed.hostname);
  if (!isHttps && !isLoopback) {
    throw new EmberLiteError("OpenSecond Lite URL must use HTTPS (or loopback HTTP for local testing).", {
      status: 0,
      code: "insecure_url",
    });
  }

  const cleanPath = parsed.pathname.replace(/\/+$/, "");
  let basePath: string;
  if (cleanPath.endsWith("/v1/chat/completions")) {
    basePath = cleanPath.slice(0, -"/chat/completions".length);
  } else if (cleanPath.endsWith("/v1")) {
    basePath = cleanPath;
  } else if (cleanPath === "" || cleanPath === "/") {
    basePath = "/v1";
  } else {
    basePath = `${cleanPath}/v1`;
  }

  const baseUrl = `${parsed.origin}${basePath}`;
  return {
    baseUrl,
    chatCompletionsUrl: `${baseUrl}/chat/completions`,
    quotaUrl: `${baseUrl}/quota`,
  };
}

function toNonNegativeNumber(value: unknown): number | null {
  if (typeof value === "number" && Number.isFinite(value) && value >= 0) return value;
  return null;
}

/** Normalizes `/v1/quota` payloads across snake_case and camelCase server fields. */
export function normalizeQuotaPayload(raw: unknown): EmberLiteQuota {
  const rec = raw && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
  const rawLimit = toNonNegativeNumber(rec.limit);
  const rawUsed = toNonNegativeNumber(rec.used);
  const rawRemaining = toNonNegativeNumber(rec.remaining);

  const limit = rawLimit ?? (rawUsed !== null && rawRemaining !== null ? rawUsed + rawRemaining : 0);
  const used = rawUsed ?? (rawLimit !== null && rawRemaining !== null ? Math.max(0, rawLimit - rawRemaining) : 0);
  const remaining = rawRemaining ?? (limit > 0 ? Math.max(0, limit - used) : 0);
  const usedRatio = limit > 0 ? Math.min(1, Math.max(0, used / limit)) : 0;

  const resetsRaw = rec.resetsAt ?? rec.resets_at;
  const resetsAt = typeof resetsRaw === "string" && resetsRaw.trim() ? resetsRaw.trim() : null;
  const tier = typeof rec.tier === "string" && rec.tier.trim() ? rec.tier.trim() : null;

  const exhausted = limit > 0 && remaining <= 0;
  const nearThreshold = limit > 0 && remaining <= Math.min(5, Math.ceil(limit * (1 - EMBER_LITE_NEAR_LIMIT_RATIO)));
  const nearingLimit = exhausted || usedRatio >= EMBER_LITE_NEAR_LIMIT_RATIO || nearThreshold;

  return {
    used,
    limit,
    remaining,
    usedRatio,
    resetsAt,
    tier,
    nearingLimit,
    exhausted,
  };
}

/** Formats a calm remaining-allowance headline and optional BYO-AI upgrade nudge. */
export function summarizeEmberLiteQuota(quota: EmberLiteQuota): EmberLiteQuotaSummary {
  if (quota.exhausted) {
    return {
      tone: "danger",
      headline:
        quota.limit > 0 ? `Free OpenSecond Lite quota reached (${quota.used}/${quota.limit} used)` : "Free OpenSecond Lite quota reached",
      nudge: "Connect Claude, OpenAI, Gemini, or Ollama to continue without interruption.",
    };
  }
  if (quota.nearingLimit) {
    return {
      tone: "warn",
      headline:
        quota.limit > 0
          ? `${quota.remaining} of ${quota.limit} free OpenSecond Lite messages remaining`
          : "Nearing your free OpenSecond Lite limit",
      nudge: "Getting close to your free allowance — connect Claude, OpenAI, Gemini, or Ollama anytime.",
    };
  }
  return {
    tone: "neutral",
    headline: quota.limit > 0 ? `${quota.remaining} of ${quota.limit} free OpenSecond Lite messages remaining` : "OpenSecond Lite ready",
    nudge: null,
  };
}

/** Builds a model-agnostic `/api/agent/provider` payload pointing the local server at Ember Lite. */
export function buildEmberLiteProviderRequest(options: { endpointUrl?: string | null; bearerToken?: string | null }): ProviderRequest {
  const urls = resolveEmberLiteUrls(options.endpointUrl);
  const token = options.bearerToken?.trim();
  return {
    provider: "openai-compatible",
    baseUrl: urls.baseUrl,
    model: EMBER_LITE_MODEL,
    ...(token ? { apiKey: token } : {}),
  };
}

function extractTextContent(rawContent: unknown): string {
  if (typeof rawContent === "string") return rawContent;
  if (!Array.isArray(rawContent)) return "";
  const parts: string[] = [];
  for (const part of rawContent) {
    if (!part || typeof part !== "object") continue;
    const text = (part as { text?: unknown }).text;
    if (typeof text === "string") parts.push(text);
  }
  return parts.join("");
}

function parseRetryAfterSeconds(header: string | null): number | null {
  if (!header) return null;
  const parsed = Number.parseInt(header.trim(), 10);
  return Number.isFinite(parsed) && parsed >= 0 ? parsed : null;
}

function parseErrorPayload(raw: unknown): { message: string | null; code: string | null } {
  if (!raw || typeof raw !== "object") return { message: null, code: null };
  const rec = raw as Record<string, unknown>;
  const nested = rec.error && typeof rec.error === "object" ? (rec.error as Record<string, unknown>) : null;
  const message =
    (typeof nested?.message === "string" && nested.message.trim()) ||
    (typeof rec.message === "string" && rec.message.trim()) ||
    (typeof rec.error === "string" && rec.error.trim()) ||
    null;
  const code =
    (typeof nested?.code === "string" && nested.code.trim()) ||
    (typeof rec.code === "string" && rec.code.trim()) ||
    (typeof nested?.type === "string" && nested.type.trim()) ||
    null;
  return { message, code };
}

function combineSignals(signal: AbortSignal | undefined, timeoutMs: number): { signal: AbortSignal; cleanup: () => void } {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(new Error("Request timed out")), timeoutMs);
  const onAbort = () => controller.abort(signal?.reason);
  if (signal) {
    if (signal.aborted) {
      controller.abort(signal.reason);
    } else {
      signal.addEventListener("abort", onAbort, { once: true });
    }
  }
  return {
    signal: controller.signal,
    cleanup: () => {
      clearTimeout(timer);
      signal?.removeEventListener("abort", onAbort);
    },
  };
}

/**
 * Model-agnostic OpenAI-compatible client for Ember Lite (`OPENSECOND_LITE_URL`, `model: "ember-lite"`),
 * authenticated via Clerk Bearer JWT with `/v1/quota` checks.
 */
export class EmberLiteClient {
  readonly urls: EmberLiteUrls;
  private readonly getToken: () => Promise<string | null>;
  private readonly fetchImpl: typeof fetch;
  private readonly timeoutMs: number;

  constructor(options: EmberLiteClientOptions) {
    this.urls = resolveEmberLiteUrls(options.endpointUrl);
    this.getToken = options.getToken;
    this.fetchImpl = options.fetchImpl ?? fetch;
    this.timeoutMs = options.timeoutMs ?? DEFAULT_TIMEOUT_MS;
  }

  private async requireBearerToken(): Promise<string> {
    const token = (await this.getToken())?.trim();
    if (!token) {
      throw new EmberLiteError("Sign in to your OpenSecond account to use OpenSecond Lite.", {
        status: 401,
        code: "missing_token",
        isAuthError: true,
      });
    }
    return token;
  }

  private async buildHttpError(res: Response): Promise<EmberLiteError> {
    let parsed: unknown = null;
    try {
      parsed = await res.json();
    } catch {
      parsed = null;
    }
    const { message, code } = parseErrorPayload(parsed);
    const retryAfterSec = parseRetryAfterSeconds(res.headers.get("retry-after"));
    const isAuthError = res.status === 401 || res.status === 403;
    const isQuotaExhausted = res.status === 429 || code === "quota_exceeded" || code === "insufficient_quota";
    return new EmberLiteError(
      message ??
        (isAuthError
          ? "Your OpenSecond session expired. Sign in again to continue."
          : isQuotaExhausted
            ? "Free OpenSecond Lite quota reached. Connect Claude, OpenAI, Gemini, or Ollama to continue."
            : `OpenSecond Lite request failed (${res.status}).`),
      {
        status: res.status,
        code,
        retryAfterSec,
        isAuthError,
        isQuotaExhausted,
      },
    );
  }

  async getQuota(signal?: AbortSignal): Promise<EmberLiteQuota> {
    const token = await this.requireBearerToken();
    const { signal: reqSignal, cleanup } = combineSignals(signal, this.timeoutMs);
    try {
      const res = await this.fetchImpl(this.urls.quotaUrl, {
        method: "GET",
        headers: {
          Authorization: `Bearer ${token}`,
          Accept: "application/json",
        },
        signal: reqSignal,
      });
      if (!res.ok) {
        throw await this.buildHttpError(res);
      }
      const body = (await res.json()) as unknown;
      return normalizeQuotaPayload(body);
    } finally {
      cleanup();
    }
  }

  async chatCompletion(req: EmberLiteChatCompletionRequest): Promise<EmberLiteChatCompletionResponse> {
    const token = await this.requireBearerToken();
    const { signal: reqSignal, cleanup } = combineSignals(req.signal, this.timeoutMs);
    try {
      const res = await this.fetchImpl(this.urls.chatCompletionsUrl, {
        method: "POST",
        headers: {
          Authorization: `Bearer ${token}`,
          "Content-Type": "application/json",
          Accept: "application/json",
        },
        body: JSON.stringify({
          model: req.model?.trim() || EMBER_LITE_MODEL,
          messages: req.messages,
          ...(req.temperature !== undefined ? { temperature: req.temperature } : {}),
          ...(req.maxTokens !== undefined ? { max_tokens: req.maxTokens } : {}),
          stream: false,
        }),
        signal: reqSignal,
      });
      if (!res.ok) {
        throw await this.buildHttpError(res);
      }
      const payload = (await res.json()) as {
        id?: unknown;
        model?: unknown;
        choices?: Array<{
          message?: { content?: unknown };
          finish_reason?: unknown;
        }>;
        usage?: {
          prompt_tokens?: unknown;
          completion_tokens?: unknown;
          total_tokens?: unknown;
        };
      };
      const firstChoice = payload.choices?.[0];
      const content = extractTextContent(firstChoice?.message?.content);
      const usage = payload.usage
        ? {
            promptTokens: toNonNegativeNumber(payload.usage.prompt_tokens) ?? 0,
            completionTokens: toNonNegativeNumber(payload.usage.completion_tokens) ?? 0,
            totalTokens: toNonNegativeNumber(payload.usage.total_tokens) ?? 0,
          }
        : null;
      return {
        id: typeof payload.id === "string" ? payload.id : "",
        model: typeof payload.model === "string" ? payload.model : req.model?.trim() || EMBER_LITE_MODEL,
        content,
        finishReason: typeof firstChoice?.finish_reason === "string" ? firstChoice.finish_reason : null,
        usage,
      };
    } finally {
      cleanup();
    }
  }

  async *streamChatCompletion(req: EmberLiteChatCompletionRequest): AsyncGenerator<string, void, void> {
    const token = await this.requireBearerToken();
    const { signal: reqSignal, cleanup } = combineSignals(req.signal, this.timeoutMs);
    try {
      const res = await this.fetchImpl(this.urls.chatCompletionsUrl, {
        method: "POST",
        headers: {
          Authorization: `Bearer ${token}`,
          "Content-Type": "application/json",
          Accept: "text/event-stream",
        },
        body: JSON.stringify({
          model: req.model?.trim() || EMBER_LITE_MODEL,
          messages: req.messages,
          ...(req.temperature !== undefined ? { temperature: req.temperature } : {}),
          ...(req.maxTokens !== undefined ? { max_tokens: req.maxTokens } : {}),
          stream: true,
        }),
        signal: reqSignal,
      });
      if (!res.ok) {
        throw await this.buildHttpError(res);
      }
      if (!res.body) {
        throw new EmberLiteError("OpenSecond Lite stream response contained no body.", { status: 502, code: "empty_stream" });
      }

      const reader = res.body.getReader();
      const decoder = new TextDecoder();
      let buffer = "";

      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        buffer += decoder.decode(value, { stream: true });

        while (true) {
          const newlineIndex = buffer.indexOf("\n");
          if (newlineIndex < 0) break;
          const rawLine = buffer.slice(0, newlineIndex).trim();
          buffer = buffer.slice(newlineIndex + 1);
          if (!rawLine || !rawLine.startsWith("data:")) continue;
          const data = rawLine.slice(5).trim();
          if (data === "[DONE]") return;
          try {
            const parsed = JSON.parse(data) as {
              choices?: Array<{ delta?: { content?: unknown } }>;
            };
            const chunk = extractTextContent(parsed.choices?.[0]?.delta?.content);
            if (chunk) yield chunk;
          } catch {
            // Ignore partial or malformed keepalive chunks
          }
        }
      }
    } finally {
      cleanup();
    }
  }
}
