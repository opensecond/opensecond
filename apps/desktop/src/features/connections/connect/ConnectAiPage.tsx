import { Suspense, lazy, useState } from "react";
import { Icon, useToast } from "@/design-system/index.ts";
import claudeLogo from "@/design-system/logos/claude.svg";
import ollamaLogo from "@/design-system/logos/ollama.svg";
import openaiLogo from "@/design-system/logos/openai.svg";
import { WarmButton, WarmDot, WarmLabel, WarmOption, WarmPage } from "@/design-system/warm/Warm.tsx";
import { CLAUDE_INSTALL_DOCS_URL } from "@/features/onboarding/ClaudeSubscriptionCard.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { useWarmDemo } from "@/state/warmDemo.ts";
import { DEMO_AI_IN_SPACE, DEMO_COMPUTER, DEMO_OLLAMA, DEMO_SPACES } from "./connectDemo.ts";
import { BrandTile, ConnectHeader, SpaceChips, StepBars, useSpaceChoices } from "./connectParts.tsx";

const EngineSignInPanel = lazy(() => import("../EngineSignInPanel.tsx").then((m) => ({ default: m.EngineSignInPanel })));

export type AiChoice = "claude" | "chatgpt" | "ollama";

interface AiMeta {
  name: string;
  logo: string;
  mono: boolean;
  blurb: string;
  /** The coding app a plan works through, and who makes it. */
  cli?: { name: string; maker: string; engine: "claude" | "codex"; docs?: string };
  plan?: { title: string; detail: string };
  key: { title: string; detail: string };
}

const AI: Readonly<Record<AiChoice, AiMeta>> = {
  claude: {
    name: "Claude",
    logo: claudeLogo,
    mono: false,
    blurb: "Your Claude plan, or an API key",
    cli: {
      name: "Claude Code",
      maker: "Anthropic's official app for working with Claude",
      engine: "claude",
      docs: CLAUDE_INSTALL_DOCS_URL,
    },
    plan: { title: "Your Claude plan", detail: "Pro, Max, Team or Enterprise. You sign in on claude.ai. No extra cost." },
    key: { title: "API key", detail: "Pay for what you use, from the Anthropic Console. For developers." },
  },
  chatgpt: {
    name: "ChatGPT",
    logo: openaiLogo,
    mono: true,
    blurb: "Your ChatGPT plan, or an OpenAI key",
    cli: { name: "Codex", maker: "OpenAI's app for working with ChatGPT", engine: "codex" },
    plan: { title: "Your ChatGPT plan", detail: "Plus, Pro, Team or Enterprise. You sign in on chatgpt.com. No extra cost." },
    key: { title: "API key", detail: "Pay for what you use, from the OpenAI platform. For developers." },
  },
  ollama: {
    name: "Ollama",
    logo: ollamaLogo,
    mono: true,
    blurb: "Free models on this computer",
    key: { title: "Ollama on this computer", detail: "Free, and nothing leaves this computer." },
  },
};

function initialChoice(app: string | undefined): AiChoice {
  return app === "chatgpt" || app === "ollama" ? app : "claude";
}

/**
 * Apps › Connect AI (W8.1): bring the AI plan you already pay for. Pick Claude, ChatGPT or Ollama, the Space it is for
 * and how to sign in; "Install and continue" starts the guided setup and sign-in on the computer that runs OpenSecond.
 */
export function ConnectAiPage() {
  const store = useWorkspaceStoreApi();
  const demo = useWarmDemo();
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const client = useWorkspace((s) => s.getClient());
  const route = useWorkspace((s) => s.route);
  const { pushToast } = useToast();
  const liveSpaces = useSpaceChoices();
  const spaces = demo ? DEMO_SPACES : liveSpaces;

  const [choice, setChoice] = useState<AiChoice>(() => initialChoice(route.kind === "appConnect" ? route.app : undefined));
  const [spaceId, setSpaceId] = useState<number>(() => (demo ? 2 : (spaces[0]?.id ?? 1)));
  const [method, setMethod] = useState<"plan" | "key">("plan");
  const [signingIn, setSigningIn] = useState(false);

  const ai = AI[choice];
  const spaceName = spaces.find((s) => s.id === spaceId)?.label ?? "Personal";
  const computer = demo ? DEMO_COMPUTER : null;
  const usesPlan = Boolean(ai.cli && ai.plan && method === "plan");

  const pick = (next: AiChoice) => {
    setChoice(next);
    setSigningIn(false);
    if (!AI[next].plan) setMethod("key");
    else setMethod("plan");
  };
  const leave = () => store.getState().navigate({ kind: "connections" });
  const openKeys = () => store.getState().navigate({ kind: "settings", pane: "credentials" });
  const go = () => {
    if (usesPlan) setSigningIn(true);
    else openKeys();
  };

  const chipLabel = (id: number, label: string) => (demo && DEMO_AI_IN_SPACE[choice]?.includes(id) ? `${label} · has ${ai.name}` : label);

  return (
    <WarmPage testId="connect-ai-page" look="w8.1">
      <ConnectHeader title="Connect AI" />
      <div className="cn-body">
        <section aria-label="Bring your AI" className="cn-col w-[330px] flex-none gap-2.5">
          <div className="mb-1.5">
            <h1 className="cn-title">Bring your AI</h1>
            <p className="wk-mt mt-1 text-tab">
              Your teammates think with the plan you already pay for. Add as many as you like, one space each.
            </p>
          </div>
          <div role="radiogroup" aria-label="Which AI" className="flex flex-col gap-2.5">
            {(Object.keys(AI) as AiChoice[]).map((id) => (
              <WarmOption
                key={id}
                testId={`connect-ai-${id}`}
                checked={choice === id}
                onSelect={() => pick(id)}
                className="items-center !p-3.5"
                lead={<BrandTile logo={AI[id].logo} mono={AI[id].mono} size={42} glyph={22} radius={12} />}
                trail={<span aria-hidden="true" className={choice === id ? "wk-radio on" : "wk-radio"} />}
                title={AI[id].name}
                detail={AI[id].blurb}
              />
            ))}
          </div>
          {demo && (
            <div data-testid="connect-ai-ollama-found" className="wk-cc mt-1 px-3.5 py-3">
              <p className="flex items-center gap-2 text-list font-semibold">
                <WarmDot tone="ok" />
                Found Ollama {DEMO_OLLAMA.version} on {DEMO_COMPUTER}
              </p>
              <p className="wk-mt wk-meta mt-0.5">
                {DEMO_OLLAMA.models.slice(0, -1).join(", ")} and {DEMO_OLLAMA.models.at(-1)} are already downloaded. Nothing leaves this
                computer.
              </p>
            </div>
          )}
          <span className="flex-1" />
          <div className="flex items-center gap-2.5 rounded-[14px] border border-[var(--eh-border-subtle)] px-3.5 py-3">
            <Icon name="lock" aria-hidden="true" className="h-4 w-4 shrink-0 text-[var(--eh-text-muted)]" />
            <span className="wk-meta wk-mt">Your sign-in goes straight to the provider. OpenSecond never sees your password.</span>
          </div>
        </section>

        <section aria-label={`Add a ${ai.name} account`} className="wk-card cn-col min-w-0 flex-1 px-[26px] py-[22px]">
          <div className="flex items-center gap-3.5">
            <BrandTile logo={ai.logo} mono={ai.mono} size={46} glyph={24} radius={13} />
            <div className="min-w-0 flex-1">
              <p className="wk-xs wk-mt">Apps · AI assistants · {ai.name}</p>
              <h2 className="cn-title md">{choice === "ollama" ? "Use Ollama on this computer" : `Add a ${ai.name} account`}</h2>
            </div>
            <StepBars step={signingIn ? 2 : 1} of={3} caption={signingIn ? "Sign in" : "Choose"} />
          </div>

          <WarmLabel className="cn-lab">Which space is it for?</WarmLabel>
          <SpaceChips
            label="Which space is it for?"
            choices={spaces.map((s) => ({ ...s, label: chipLabel(s.id, s.label) }))}
            value={spaceId}
            onChange={setSpaceId}
            onNewSpace={() => store.getState().navigate({ kind: "space" })}
          />

          {signingIn && ai.cli ? (
            <div data-testid="connect-ai-signin" className="mt-5 min-h-0 flex-1">
              <Suspense fallback={<p className="wk-meta wk-mt">Loading sign-in…</p>}>
                <EngineSignInPanel
                  engine={ai.cli.engine}
                  client={client}
                  isPreview={isPreview}
                  initialSpaceIds={[spaceId]}
                  onConnected={() => {
                    pushToast({ title: `${ai.name} is ready for ${spaceName}`, tone: "success" });
                    leave();
                  }}
                  onFallbackApiKey={openKeys}
                  onOpenDevices={() => store.getState().navigate({ kind: "settings", pane: "devices" })}
                />
              </Suspense>
            </div>
          ) : (
            <>
              {ai.plan && (
                <>
                  <WarmLabel className="cn-lab">How do you want to sign in?</WarmLabel>
                  <div role="radiogroup" aria-label="How do you want to sign in?" className="grid grid-cols-2 gap-3">
                    <WarmOption
                      testId="connect-ai-method-plan"
                      checked={method === "plan"}
                      onSelect={() => setMethod("plan")}
                      title={
                        <>
                          {ai.plan.title} <span className="cn-pill sun">Recommended</span>
                        </>
                      }
                      detail={ai.plan.detail}
                    />
                    <WarmOption
                      testId="connect-ai-method-key"
                      checked={method === "key"}
                      onSelect={() => setMethod("key")}
                      title={ai.key.title}
                      detail={ai.key.detail}
                    />
                  </div>
                </>
              )}

              {usesPlan && ai.cli ? (
                <>
                  <WarmLabel className="cn-lab">What I&apos;ll set up first</WarmLabel>
                  <div className="overflow-hidden rounded-2xl border border-[var(--eh-border)]">
                    <div className="flex items-center gap-3 px-4 py-3">
                      <BrandTile logo={ai.logo} mono={ai.mono} size={34} glyph={18} radius={10} />
                      <div className="min-w-0 flex-1">
                        <b className="block text-row">{ai.cli.name}</b>
                        <p className="wk-meta wk-mt">{ai.cli.maker}</p>
                      </div>
                      {demo && <span className="wk-meta wk-mt">Not on this computer yet</span>}
                    </div>
                    <p className="wk-mt border-t border-[var(--eh-border-subtle)] px-4 py-2.5 text-list leading-normal">
                      Your {ai.name} plan works through {ai.cli.name}, so that&apos;s how Coder hands work to {ai.name}. I install it and
                      keep it up to date. This account gets its own settings, so it never touches your other ones.
                    </p>
                    <div className="wk-meta wk-mt flex justify-between border-t border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-4 py-[9px]">
                      <span>
                        Runs on <b className="text-[var(--eh-text)]">{computer ?? "the computer OpenSecond lives on"}</b>
                        {demo && " · Change"}
                      </span>
                      {ai.cli.docs && (
                        <a href={ai.cli.docs} target="_blank" rel="noreferrer" className="wk-lnk wk-meta">
                          See the install command
                        </a>
                      )}
                    </div>
                  </div>

                  <WarmLabel className="cn-lab">What happens next</WarmLabel>
                  <ol className="grid grid-cols-3 gap-2.5">
                    <li className="cn-next">
                      <span>1 · Now</span>
                      <b>Install {ai.cli.name}</b>
                      <p>About a minute{computer ? `, on ${computer}` : ""}</p>
                    </li>
                    <li className="cn-next">
                      <span>2 · Your browser</span>
                      <b>Sign in on {choice === "claude" ? "claude.ai" : "chatgpt.com"}</b>
                      <p>Use your {spaceName} account</p>
                    </li>
                    <li className="cn-next">
                      <span>3 · Done</span>
                      <b>Coder can use it</b>
                      <p>Only for {spaceName} work</p>
                    </li>
                  </ol>
                </>
              ) : (
                <>
                  <WarmLabel className="cn-lab">{choice === "ollama" ? "Models on this computer" : "Where the key goes"}</WarmLabel>
                  {choice === "ollama" && demo ? (
                    <div className="wk-card px-4 py-1">
                      {DEMO_OLLAMA.models.map((m) => (
                        <div key={m} className="cn-row first:border-t-0">
                          <Icon name="cpu" aria-hidden="true" className="h-4 w-4 text-[var(--eh-text-muted)]" />
                          <div>
                            <b className="wk-mono">{m}</b>
                          </div>
                          <span className="wk-xs wk-mt">Downloaded</span>
                        </div>
                      ))}
                    </div>
                  ) : (
                    <p className="cn-box">
                      {choice === "ollama"
                        ? "Point OpenSecond at Ollama on this computer in Sign-ins & keys. Nothing leaves this computer."
                        : "You paste the key once in Sign-ins & keys. It stays on the computer OpenSecond lives on."}
                    </p>
                  )}
                </>
              )}
            </>
          )}

          <div className="mt-auto flex items-center gap-2.5 pt-4">
            <span className="wk-meta wk-mt flex-1">
              {signingIn
                ? "You can stop any time; nothing changes until you finish signing in."
                : "Nothing is installed until you press the button."}
            </span>
            <WarmButton tone="quiet" data-testid="connect-ai-cancel" onClick={signingIn ? () => setSigningIn(false) : leave}>
              {signingIn ? "Back" : "Cancel"}
            </WarmButton>
            {!signingIn && (
              <WarmButton
                tone="sun"
                size="lg"
                data-testid="connect-ai-go"
                onClick={go}
                trail={<Icon name="arrow-right" aria-hidden="true" className="h-4 w-4" />}
              >
                {usesPlan ? "Install and continue" : choice === "ollama" ? "Use these models" : "Add an API key"}
              </WarmButton>
            )}
          </div>
        </section>
      </div>
    </WarmPage>
  );
}
