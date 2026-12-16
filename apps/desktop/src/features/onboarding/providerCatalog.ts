import type { ProviderKind, ProviderRequest } from "@/api/types.ts";

export type FieldRequirement = "no" | "optional" | "required";

export interface ProviderMeta {
  id: ProviderKind;
  label: string;
  defaultUrl: string;
  takesKey: FieldRequirement;
  takesBaseUrl: FieldRequirement;
  takesCliPaths: boolean;
}

export const PROVIDER_CATALOG: ProviderMeta[] = [
  {
    id: "claude",
    label: "Claude Subscription (Claude Code — Pro / Max)",
    defaultUrl: "",
    takesKey: "no",
    takesBaseUrl: "no",
    takesCliPaths: true,
  },
  {
    id: "anthropic",
    label: "Anthropic (Claude API)",
    defaultUrl: "",
    takesKey: "required",
    takesBaseUrl: "no",
    takesCliPaths: false,
  },
  {
    id: "openai",
    label: "OpenAI API",
    defaultUrl: "https://api.openai.com/v1",
    takesKey: "required",
    takesBaseUrl: "optional",
    takesCliPaths: false,
  },
  {
    id: "openrouter",
    label: "OpenRouter",
    defaultUrl: "https://openrouter.ai/api",
    takesKey: "required",
    takesBaseUrl: "optional",
    takesCliPaths: false,
  },
  {
    id: "deepseek",
    label: "DeepSeek",
    defaultUrl: "https://api.deepseek.com",
    takesKey: "required",
    takesBaseUrl: "optional",
    takesCliPaths: false,
  },
  {
    id: "ollama",
    label: "Ollama (Local)",
    defaultUrl: "http://localhost:11434",
    takesKey: "no",
    takesBaseUrl: "optional",
    takesCliPaths: false,
  },
  {
    id: "anthropic-compatible",
    label: "Anthropic-Compatible",
    defaultUrl: "",
    takesKey: "required",
    takesBaseUrl: "required",
    takesCliPaths: false,
  },
  {
    id: "openai-compatible",
    label: "OpenAI-Compatible",
    defaultUrl: "",
    takesKey: "optional",
    takesBaseUrl: "required",
    takesCliPaths: false,
  },
];

export const API_PROVIDER_CATALOG = PROVIDER_CATALOG.filter((entry) => entry.id !== "claude");

export function getProviderMeta(id: ProviderKind): ProviderMeta {
  return (
    PROVIDER_CATALOG.find((entry) => entry.id === id) ?? {
      id,
      label: id,
      defaultUrl: "",
      takesKey: "optional",
      takesBaseUrl: "optional",
      takesCliPaths: false,
    }
  );
}

export function buildProviderRequest(input: {
  provider: ProviderKind;
  apiKey?: string;
  baseUrl?: string;
  model?: string;
  fastModel?: string;
  binaryPath?: string;
  configDir?: string;
}): ProviderRequest {
  const meta = getProviderMeta(input.provider);
  const req: ProviderRequest = { provider: input.provider };

  const key = input.apiKey?.trim();
  if (key && meta.takesKey !== "no") req.apiKey = key;

  const baseUrl = input.baseUrl?.trim();
  if (baseUrl && meta.takesBaseUrl !== "no") req.baseUrl = baseUrl;

  const model = input.model?.trim();
  if (model) req.model = model;

  const fastModel = input.fastModel?.trim();
  if (fastModel) req.fastModel = fastModel;

  const binaryPath = input.binaryPath?.trim();
  if (binaryPath && meta.takesCliPaths) req.binaryPath = binaryPath;

  const configDir = input.configDir?.trim();
  if (configDir && meta.takesCliPaths) req.configDir = configDir;

  return req;
}

export type OnboardingApiProviderId =
  "openrouter" | "mistral" | "anthropic" | "openai" | "gemini" | "ollama" | "anthropic-compatible" | "openai-compatible";

export interface OnboardingApiProviderMeta {
  id: OnboardingApiProviderId;
  label: string;
  serverProvider: ProviderKind;
  defaultUrl: string;
  defaultModel: string;
  takesKey: FieldRequirement;
  takesBaseUrl: FieldRequirement;
}

export const ONBOARDING_API_PROVIDERS: readonly OnboardingApiProviderMeta[] = [
  {
    id: "openrouter",
    label: "OpenRouter",
    serverProvider: "openrouter",
    defaultUrl: "https://openrouter.ai/api",
    defaultModel: "",
    takesKey: "required",
    takesBaseUrl: "no",
  },
  {
    id: "mistral",
    label: "Mistral",
    serverProvider: "openai-compatible",
    defaultUrl: "https://api.mistral.ai/v1",
    defaultModel: "mistral-medium-latest",
    takesKey: "required",
    takesBaseUrl: "optional",
  },
  {
    id: "anthropic",
    label: "Anthropic (Claude API)",
    serverProvider: "anthropic",
    defaultUrl: "",
    defaultModel: "",
    takesKey: "required",
    takesBaseUrl: "no",
  },
  {
    id: "openai",
    label: "OpenAI API",
    serverProvider: "openai",
    defaultUrl: "https://api.openai.com/v1",
    defaultModel: "gpt-4.1",
    takesKey: "required",
    takesBaseUrl: "optional",
  },
  {
    id: "gemini",
    label: "Google Gemini",
    serverProvider: "openai-compatible",
    defaultUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
    defaultModel: "gemini-2.5-flash",
    takesKey: "required",
    takesBaseUrl: "optional",
  },
  {
    id: "ollama",
    label: "Ollama (Local)",
    serverProvider: "ollama",
    defaultUrl: "http://localhost:11434",
    defaultModel: "llama3.2",
    takesKey: "no",
    takesBaseUrl: "optional",
  },
  {
    id: "anthropic-compatible",
    label: "Anthropic-Compatible",
    serverProvider: "anthropic-compatible",
    defaultUrl: "",
    defaultModel: "",
    takesKey: "required",
    takesBaseUrl: "required",
  },
  {
    id: "openai-compatible",
    label: "OpenAI-Compatible",
    serverProvider: "openai-compatible",
    defaultUrl: "",
    defaultModel: "",
    takesKey: "optional",
    takesBaseUrl: "required",
  },
];

export function getOnboardingApiProviderMeta(id: OnboardingApiProviderId): OnboardingApiProviderMeta {
  return ONBOARDING_API_PROVIDERS.find((entry) => entry.id === id) ?? ONBOARDING_API_PROVIDERS[0]!;
}

export function buildOnboardingProviderRequest(input: {
  provider: OnboardingApiProviderId;
  apiKey?: string;
  baseUrl?: string;
  model?: string;
}): ProviderRequest {
  const meta = getOnboardingApiProviderMeta(input.provider);
  const resolvedBaseUrl = input.baseUrl?.trim() || (meta.defaultUrl && meta.serverProvider === "openai-compatible" ? meta.defaultUrl : "");
  const resolvedModel = input.model?.trim() || meta.defaultModel;
  return buildProviderRequest({
    provider: meta.serverProvider,
    apiKey: input.apiKey,
    baseUrl: meta.takesBaseUrl !== "no" ? resolvedBaseUrl : undefined,
    model: resolvedModel || undefined,
  });
}
