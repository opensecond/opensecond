import { useState } from "react";
import type { PairingCode } from "@/api/types.ts";
import {
  Button,
  Dialog,
  Icon,
  IconButton,
  Input,
  LivingEmberMark,
  QUIET_THEME_OPTIONS,
  useTheme,
  useToast,
} from "@/design-system/index.ts";
import { firstChatBrain } from "@/features/onboarding/firstChat.ts";
import { ChipGlyph, PhoneHandoffArt, delay } from "@/features/onboarding/onboardingArt.tsx";
import { QrMatrixSvg } from "@/features/settings/QrMatrixSvg.tsx";
import { QuietThemeTile } from "@/features/settings/QuietThemeTile.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export interface FirstChatWelcomeProps {
  /** Ends the First Chat: the room falls back to its usual greeting. */
  onDone: () => void;
  /** Puts the cursor in the composer. */
  onFocusComposer: () => void;
}

const CHIP =
  "ob-rise inline-flex items-center gap-1.5 rounded-full border border-[var(--eh-border)] px-3 py-1.5 text-list text-[var(--eh-text)] transition-colors hover:border-[var(--eh-border-heavy)] hover:bg-[var(--eh-control-fill)]";

function Bubble({ children, testId }: { children: React.ReactNode; testId?: string }) {
  return (
    <div data-testid={testId} className="ob-rise flex gap-3">
      <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface)] text-[var(--eh-text)]">
        <LivingEmberMark size={18} />
      </span>
      <div className="flex min-w-0 flex-1 flex-col gap-2">
        <span className="flex items-baseline gap-2">
          <span className="text-list font-semibold text-[var(--eh-text)]">OpenSecond</span>
          <span className="text-caption text-[var(--eh-text-faint)]">just now</span>
        </span>
        {children}
      </div>
    </div>
  );
}

/**
 * First Chat: conversational onboarding in the main room's empty state. Three working chips — pair a phone, pick a
 * name and theme, or start the first task — and it disappears once the person sends a message or dismisses it.
 */
export function FirstChatWelcome({ onDone, onFocusComposer }: FirstChatWelcomeProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const { quietTheme, setPreset, setAppearance } = useTheme();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const activeUrl = useWorkspace((s) => s.activeUrl);
  // Only a name the person gave; the server default stays a placeholder.
  const currentName = useWorkspace((s) => (s.state?.emberName?.custom ? s.state.emberName.name : undefined));
  const live = connectionMode !== "preview";

  const [brain] = useState(firstChatBrain);
  const [personalizing, setPersonalizing] = useState(false);
  const [name, setName] = useState(currentName ?? "");
  const [pairing, setPairing] = useState<PairingCode | null>(null);
  const [phoneOpen, setPhoneOpen] = useState(false);

  const openPhone = async () => {
    setPhoneOpen(true);
    const client = store.getState().getClient();
    try {
      setPairing(client && live ? await client.mintPairingCode() : { ok: true, code: "PAIR-2048", expires: "" });
    } catch (err) {
      setPhoneOpen(false);
      pushToast({ title: err instanceof Error ? err.message : "Could not generate a pairing code", tone: "danger" });
    }
  };

  const saveName = async () => {
    const client = store.getState().getClient();
    if (client && live && name.trim()) {
      await client.renameEmber(name.trim());
      await store.getState().refreshRoomState();
    }
    pushToast({ title: "Name saved", tone: "success" });
  };

  const chips: readonly { id: "phone" | "personalize" | "task"; label: string; run: () => void }[] = [
    {
      id: "phone",
      label: "Connect my phone",
      run: () => {
        openPhone().catch(() => undefined);
      },
    },
    { id: "personalize", label: "Pick name & theme", run: () => setPersonalizing(true) },
    {
      id: "task",
      label: "Start my first task",
      run: () => {
        onDone();
        onFocusComposer();
      },
    },
  ];

  const qrValue =
    pairing?.link ??
    (pairing ? `opensecond://connect?code=${encodeURIComponent(pairing.code)}&server=${encodeURIComponent(activeUrl ?? "")}` : "");

  return (
    <div data-testid="first-chat-welcome" className="ob-mono relative mb-8 flex flex-col gap-5">
      <IconButton
        aria-label="Dismiss welcome"
        data-testid="first-chat-dismiss"
        size="sm"
        variant="ghost"
        className="absolute top-0 right-0"
        icon={<Icon name="x" className="h-3.5 w-3.5" />}
        onClick={onDone}
      />
      <Bubble>
        {brain && (
          <span data-testid="first-chat-brain" className="flex items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">
            <Icon name="check" className="h-3.5 w-3.5 text-[var(--eh-text)]" />
            Thinking with {brain}
          </span>
        )}
        <p className="text-chat text-[var(--eh-text)]">
          I&apos;m running privately on this computer. Want to set anything up first, or jump straight in?
        </p>
        <div className="flex flex-wrap gap-2">
          {chips.map((chip, i) => (
            <button
              key={chip.id}
              type="button"
              data-testid={`first-chat-chip-${chip.id}`}
              className={CHIP}
              style={delay(140 + i * 60)}
              onClick={chip.run}
            >
              <ChipGlyph kind={chip.id} />
              {chip.label}
            </button>
          ))}
        </div>
      </Bubble>

      {personalizing && (
        <Bubble testId="first-chat-personalize">
          <p className="text-chat text-[var(--eh-text)]">Sure — what should I be called, and how should things look?</p>
          <div className="flex flex-col gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3">
            <div className="flex items-end gap-2">
              <div className="flex-1">
                <Input label="Assistant name" value={name} onChange={(e) => setName(e.target.value)} placeholder="Your assistant" />
              </div>
              <Button
                variant="secondary"
                data-testid="first-chat-save-name"
                onClick={() => {
                  saveName().catch((err: unknown) => {
                    pushToast({ title: err instanceof Error ? err.message : "Could not save the name", tone: "danger" });
                  });
                }}
              >
                Save
              </Button>
            </div>
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-4" role="group" aria-label="Theme">
              {QUIET_THEME_OPTIONS.map((option, i) => (
                <div key={option.id} className="ob-rise" style={delay(i * 50)}>
                  <QuietThemeTile
                    option={option}
                    testId={`first-chat-theme-${option.id}`}
                    className="h-full w-full"
                    active={quietTheme === option.id}
                    onSelect={() => {
                      setPreset(option.preset);
                      setAppearance(option.appearance);
                      store
                        .getState()
                        .syncThemeToServer({ preset: option.preset, appearance: option.appearance })
                        .catch(() => undefined);
                    }}
                  />
                </div>
              ))}
            </div>
          </div>
        </Bubble>
      )}

      <p className="ob-rise text-center text-caption text-[var(--eh-text-faint)]" style={delay(340)}>
        Setup is optional — everything here lives in Settings too.
      </p>

      <Dialog open={phoneOpen} onOpenChange={setPhoneOpen} size="sm" title="Connect your phone" data-testid="first-chat-phone-dialog">
        <div className="ob-mono flex flex-col items-center gap-3 py-2 text-center">
          <PhoneHandoffArt />
          <p className="text-caption text-[var(--eh-text-muted)]">Scan with the OpenSecond app to reach this computer from anywhere.</p>
          {pairing ? (
            <>
              <QrMatrixSvg value={qrValue} sizePx={168} label="Phone pairing QR" />
              <span data-testid="first-chat-pair-code" className="font-mono text-body font-semibold tracking-widest text-[var(--eh-text)]">
                {pairing.code}
              </span>
            </>
          ) : (
            <Icon name="loader" className="h-5 w-5 animate-spin text-[var(--eh-text-muted)]" />
          )}
          <Button
            size="sm"
            variant="ghost"
            onClick={() => {
              setPhoneOpen(false);
              store.getState().navigate({ kind: "settings", pane: "devices" });
            }}
          >
            More in Settings › Devices
          </Button>
        </div>
      </Dialog>
    </div>
  );
}
