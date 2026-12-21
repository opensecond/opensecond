import { useState, type DragEvent } from "react";
import { parseTeammateImport } from "@/app/routes.ts";
import { CastTile, Icon } from "@/design-system/index.ts";
import { WarmButton, WarmOption, WarmSeg } from "@/design-system/warm/Warm.tsx";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { TEAMMATE_TEMPLATES, type TeammateDraft } from "./teammatesModel.ts";

export type AddTab = "describe" | "template" | "import";

export interface AddTeammatePanelProps {
  tab: AddTab;
  onTabChange: (tab: AddTab) => void;
  description: string;
  onDescriptionChange: (text: string) => void;
  /** The teammate drafted from the description, once there is one. */
  draft: TeammateDraft | null;
  /** True when the Lead drafted it; otherwise you name it yourself. */
  drafted: boolean;
  name: string;
  onNameChange: (name: string) => void;
  adding: boolean;
  onAdd: () => void;
  onEditFirst: () => void;
  /** Opens the Import teammate window, with a code or link when one was pasted or dropped. */
  onImport: (code?: string) => void;
  onClose: () => void;
}

/**
 * Add a teammate (W4.2): describe one, start from a template, or import one. The Lead's draft shows what it will watch,
 * what it can do, what it asks first and when it runs; "Yes, add" keeps it and "Edit first" opens its setup.
 */
export function AddTeammatePanel({
  tab,
  onTabChange,
  description,
  onDescriptionChange,
  draft,
  drafted,
  name,
  onNameChange,
  adding,
  onAdd,
  onEditFirst,
  onImport,
  onClose,
}: AddTeammatePanelProps) {
  const [code, setCode] = useState("");
  const [over, setOver] = useState(false);
  const shownName = drafted ? (draft?.name ?? "") : name.trim();

  const onDrop = (e: DragEvent<HTMLButtonElement>) => {
    e.preventDefault();
    setOver(false);
    const text = e.dataTransfer?.getData("text/plain") ?? "";
    const file = e.dataTransfer?.files?.[0];
    if (file && /\.md$/i.test(file.name)) {
      // A teammate file carries its import link; the Import window reads the rest.
      void file
        .text()
        .then((body) => {
          const link = body.match(/opensecond:\/{0,2}(?:import\/)?teammate\/[a-z0-9-]+/i)?.[0];
          onImport(link ? (parseTeammateImport(link) ?? undefined) : undefined);
        })
        .catch(() => onImport());
      return;
    }
    onImport(parseTeammateImport(text, { allowBareSlug: true }) ?? (text.trim() || undefined));
  };

  return (
    <section data-testid="add-teammate-panel" aria-label="Add a teammate" className="wk-cw tm-add">
      <div className="tm-add-h">
        <b>Add a teammate</b>
        <button type="button" className="tm-x" aria-label="Close" data-testid="add-teammate-close" onClick={onClose}>
          <Icon name="x" className="h-4 w-4" aria-hidden="true" />
        </button>
      </div>
      <WarmSeg<AddTab>
        label="How to add"
        testId="add-teammate-tab"
        value={tab}
        onChange={onTabChange}
        options={[
          { id: "describe", label: "Describe" },
          { id: "template", label: "Template" },
          { id: "import", label: "Import" },
        ]}
      />

      {tab === "describe" && (
        <>
          <textarea
            data-testid="add-teammate-description"
            aria-label="Describe the teammate"
            className="tm-desc"
            rows={3}
            value={description}
            placeholder="Someone who watches… and tells me…"
            onChange={(e) => onDescriptionChange(e.target.value)}
          />
          {draft && (
            <>
              <div className="tm-by">
                {drafted ? (
                  <>
                    <CastTile role="lead" size={22} radius={7} />
                    <span>OpenSecond drafted this teammate</span>
                  </>
                ) : (
                  <span>Name it, then add it. You can change everything in its setup.</span>
                )}
              </div>
              <div className="wk-card tm-draft" data-testid="teammate-draft">
                <div className="tm-who">
                  <CastTile role={castRoleFor({ id: shownName || "new", name: shownName })} size={40} radius={12} />
                  <div className="min-w-0 flex-1">
                    <div className="tm-draft-name">
                      {drafted ? (
                        draft.name
                      ) : (
                        <input
                          data-testid="teammate-draft-name"
                          aria-label="Teammate name"
                          placeholder="Name it"
                          value={name}
                          onChange={(e) => onNameChange(e.target.value)}
                        />
                      )}
                    </div>
                    <div className="wk-xs wk-mt">{draft.detail}</div>
                  </div>
                </div>
                <div className="mt-2">
                  {draft.rows.map((r) => (
                    <div key={r.k} className="tm-kv">
                      <span>{r.k}</span>
                      <span>{r.v}</span>
                    </div>
                  ))}
                </div>
              </div>
              <div className="tm-acts">
                <WarmButton tone="sun" size="sm" data-testid="add-teammate-yes" disabled={!shownName || adding} onClick={onAdd}>
                  {shownName ? `Yes, add ${shownName}` : "Yes, add it"}
                </WarmButton>
                <WarmButton size="sm" data-testid="add-teammate-edit" onClick={onEditFirst}>
                  Edit first
                </WarmButton>
              </div>
            </>
          )}
        </>
      )}

      {tab === "template" && (
        <div role="radiogroup" aria-label="Templates" className="tm-tpls">
          {TEAMMATE_TEMPLATES.map((t) => (
            <WarmOption
              key={t.role}
              testId={`teammate-template-${t.role}`}
              checked={!drafted && name === t.name && description === t.description}
              lead={<CastTile role={t.role} size={36} radius={11} />}
              title={t.name}
              detail={t.description}
              onSelect={() => {
                onNameChange(t.name);
                onDescriptionChange(t.description);
                onTabChange("describe");
              }}
            />
          ))}
        </div>
      )}

      {tab === "import" && (
        <form
          className="tm-import"
          onSubmit={(e) => {
            e.preventDefault();
            onImport(parseTeammateImport(code, { allowBareSlug: true }) ?? (code.trim() || undefined));
          }}
        >
          <label className="wk-inp">
            <Icon name="link" aria-hidden="true" className="h-4 w-4 shrink-0" />
            <input
              data-testid="add-teammate-code"
              aria-label="Teammate link or code"
              placeholder="Paste a link or code"
              value={code}
              onChange={(e) => setCode(e.target.value)}
            />
          </label>
          <div>
            <WarmButton type="submit" size="sm" tone="sun" data-testid="add-teammate-import">
              Import
            </WarmButton>
          </div>
        </form>
      )}

      <button
        type="button"
        data-testid="add-teammate-drop"
        className={over ? "tm-drop over" : "tm-drop"}
        onClick={() => onImport()}
        onDragOver={(e) => {
          e.preventDefault();
          setOver(true);
        }}
        onDragLeave={() => setOver(false)}
        onDrop={onDrop}
      >
        <Icon name="upload" aria-hidden="true" className="h-[18px] w-[18px] shrink-0" />
        <span>Or drop a teammate file (.md) or paste a link to import one</span>
      </button>
    </section>
  );
}
