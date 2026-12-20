import {
  Icon,
  IconButton,
  Popover,
  SegmentedControl,
  useTheme,
  type Appearance,
  type ChatStyle,
  type ContrastMode,
  APPEARANCE_LABELS,
} from "@/design-system/index.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

/** Quick theme popover synced bidirectionally with `ThemeProvider` and `POST /api/theme`. */
export function ThemePopover() {
  const store = useWorkspaceStoreApi();
  const { choice, contrast, chatStyle, setAppearance, setContrast, setChatStyle } = useTheme();

  const handleAppearance = (next: Appearance) => {
    setAppearance(next);
    store
      .getState()
      .syncThemeToServer({ appearance: next })
      .catch(() => undefined);
  };

  const handleChatStyle = (nextStyle: ChatStyle) => {
    setChatStyle(nextStyle);
    store
      .getState()
      .syncThemeToServer({ chatStyle: nextStyle })
      .catch(() => undefined);
  };

  const handleContrast = (nextContrast: ContrastMode) => {
    setContrast(nextContrast);
    store
      .getState()
      .syncThemeToServer({ contrast: nextContrast })
      .catch(() => undefined);
  };

  return (
    <Popover
      align="end"
      trigger={({ toggle, ...aria }) => (
        <IconButton
          size="sm"
          variant="ghost"
          aria-label="Theme & appearance"
          tooltip="Theme & appearance"
          onClick={toggle}
          icon={<Icon name="palette" className="h-3.5 w-3.5" />}
          {...aria}
        />
      )}
    >
      <div className="flex w-[328px] flex-col gap-3 p-1">
        <div>
          <div className="mb-1.5 text-micro font-semibold uppercase tracking-[0.05em] text-[var(--eh-text-faint)]">Appearance</div>
          <SegmentedControl<Appearance>
            size="sm"
            fullWidth
            aria-label="Appearance mode"
            value={choice.appearance}
            onChange={handleAppearance}
            options={[
              { value: "light", label: APPEARANCE_LABELS.light },
              { value: "dark", label: APPEARANCE_LABELS.dark },
              { value: "system", label: APPEARANCE_LABELS.system },
            ]}
          />
        </div>

        <div className="grid grid-cols-2 gap-2">
          <div>
            <div className="mb-1 text-micro font-semibold uppercase tracking-[0.05em] text-[var(--eh-text-faint)]">Chat style</div>
            <SegmentedControl<ChatStyle>
              size="sm"
              fullWidth
              aria-label="Quick chat style"
              value={chatStyle}
              onChange={handleChatStyle}
              options={[
                { value: "open", label: "Open" },
                { value: "bubbles", label: "Bubbles" },
              ]}
            />
          </div>
          <div>
            <div className="mb-1 text-micro font-semibold uppercase tracking-[0.05em] text-[var(--eh-text-faint)]">Contrast</div>
            <SegmentedControl<ContrastMode>
              size="sm"
              fullWidth
              aria-label="Quick contrast"
              value={contrast}
              onChange={handleContrast}
              options={[
                { value: "standard", label: "Standard" },
                { value: "high", label: "High" },
              ]}
            />
          </div>
        </div>
      </div>
    </Popover>
  );
}
