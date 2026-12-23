import { useState } from "react";
import type {
  AcpRegistryAgent,
  ConfigValue,
  EnvWrite,
  ProviderField,
  ProviderInstance,
  ProvidersPage,
  ProviderWrite,
} from "@/api/types.ts";
import { Button, Dialog, Icon, IconButton, Input, ROOM_ICON_PALETTE, Select, Switch, useToast } from "@/design-system/index.ts";
import { ProviderBadge } from "./ProviderBadge.tsx";
import type { ProvidersSource } from "./providersStore.ts";
import { createProvider, removeProvider, writeProvider } from "./providerWrites.ts";
import "./providerEditor.css";

import AcpRegistryPicker from "./AcpRegistryPicker.tsx";

const ID_RE = /^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$/;
const ENV_RE = /^[A-Za-z_][A-Za-z0-9_]{0,127}$/;
const ENV_REFUSED =
  /^(PATH|HOME|USER|SHELL|IFS|ENV|BASH_ENV|PS4|PROMPT_COMMAND|NODE_(OPTIONS|PATH|EXTRA_CA_CERTS)|PYTHON(PATH|STARTUP|HOME)|PERL5(OPT|LIB)|RUBY(OPT|LIB)|JAVA_TOOL_OPTIONS|_JAVA_OPTIONS|GIT_SSH_COMMAND|GIT_EXEC_PATH|SSH_AUTH_SOCK|CLAUDE_CONFIG_DIR|TMPDIR|(LD|DYLD|OPENSECOND)_.*)$/i;
const STEPS = ["Provider", "Identity", "Config"];

/** An instance id from a label: lower case, other runs as `-`; then `_2`, `_3`… while `taken` holds it. */
export function deriveId(label: string, taken: readonly string[]): string {
  const base =
    label
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "")
      .slice(0, 60) || "provider";
  let id = base;
  for (let n = 2; taken.includes(id); n++) id = `${base}_${n}`;
  return id;
}

/** Why an environment variable name can't be used (the runner checks again), or `""`. */
export const envProblem = (name: string): string =>
  !ENV_RE.test(name) ? "Letters, digits and '_', not starting with a digit." : ENV_REFUSED.test(name) ? `${name} can't be set here.` : "";

/** Whether a field shows, given the form's values. */
export const shown = (f: ProviderField, v: Record<string, ConfigValue>): boolean =>
  !f.visibleWhen || f.visibleWhen.anyOf.includes(String(v[f.visibleWhen.key] ?? ""));

const filled = (v: ConfigValue | undefined) => (Array.isArray(v) ? v.some((x) => x.trim()) : Boolean(v?.trim()));
export const initials = (label: string) =>
  label
    .split(/\s+/)
    .map((w) => w[0] ?? "")
    .join("")
    .slice(0, 2)
    .toUpperCase();

interface EnvRow {
  name: string;
  value: string;
  sensitive: boolean;
  /** A sensitive value the device already holds. */
  stored?: boolean;
}

export interface ProviderEditorProps {
  mode: "add" | "edit" | "remove" | "update";
  page: ProvidersPage;
  src: ProvidersSource;
  instance?: ProviderInstance;
  /** Closes it, with the instance added or saved. */
  onClose: (done?: ProviderInstance) => void;
}

/**
 * Add provider (Provider · Identity · Config), Edit configuration, Update registry agent and Remove provider.
 * Every form field comes from the driver's descriptor; secrets are write-only and never shown again.
 */
export default function ProviderEditor({ mode, page, src, instance: i, onClose }: ProviderEditorProps) {
  const { pushToast } = useToast();
  const devices = [...new Set([...(page.devices ?? []), ...page.instances.filter((x) => x.source !== "server").map((x) => x.device)])];
  const [device, setDevice] = useState(i?.device ?? devices[0] ?? "");
  const [driver, setDriver] = useState(i?.driver ?? "");
  const [step, setStep] = useState(mode === "add" ? 0 : 2);
  const [more, setMore] = useState(false);
  const [label, setLabel] = useState(i?.label ?? "");
  const [id, setId] = useState<string | null>(null);
  const [accent, setAccent] = useState(i?.accent ?? "");
  const [values, setValues] = useState<Record<string, ConfigValue>>(i?.config ?? {});
  /** Secret fields' new text; `null` removes the stored one; left out keeps it. */
  const [secret, setSecret] = useState<Record<string, string | null>>({});
  const [env, setEnv] = useState<EnvRow[]>(() =>
    (i?.env ?? []).map((e) => ({ name: e.name, value: e.value ?? "", sensitive: e.sensitive, stored: e.secret?.set })),
  );
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [trust, setTrust] = useState<AcpRegistryAgent>();

  if (trust || mode === "update") {
    return (
      <AcpRegistryPicker
        mode="trust"
        src={src}
        device={device}
        agent={trust}
        instance={i}
        onBack={trust ? () => setTrust(undefined) : undefined}
        onClose={onClose}
      />
    );
  }

  const d = page.descriptors.find((x) => x.driver === driver);
  const fields = d?.fields ?? [];
  const vals: Record<string, ConfigValue> = {
    ...Object.fromEntries(fields.flatMap((f) => (f.options?.[0] ? [[f.key, f.options[0].value]] : []))),
    ...values,
  };
  const onDev = page.instances.filter((x) => x.device === device);
  const taken = onDev.map((x) => x.id);
  const theId = id ?? deriveId(label || d?.label || "", taken);
  const idProblem =
    mode !== "add"
      ? ""
      : !ID_RE.test(theId)
        ? "Letters, digits, '-' or '_', starting with a letter or digit."
        : taken.includes(theId)
          ? `Taken on ${device}.`
          : "";
  const badAccent = accent !== "" && !/^#[0-9a-f]{6}$/i.test(accent);
  const secretOk = (f: ProviderField) => (secret[f.key] ?? "").trim() || (secret[f.key] === undefined && i?.secrets?.[f.key]?.set);
  const missing = fields.some((f) => f.required && shown(f, vals) && !(f.control === "secret" ? secretOk(f) : filled(vals[f.key])));
  const ok = [
    Boolean(device && d),
    Boolean(label.trim()) && !idProblem && !badAccent,
    !missing && !env.some((e) => e.name.trim() && envProblem(e.name.trim())),
  ];

  const write = (): ProviderWrite => {
    const config: Record<string, ConfigValue> = {};
    for (const f of fields) {
      const v = f.control === "secret" ? secret[f.key] : vals[f.key];
      if (!shown(f, vals) || v === undefined || (mode === "add" && !filled(v ?? ""))) continue;
      config[f.key] = v === null ? "" : Array.isArray(v) ? v.map((x) => x.trim()).filter(Boolean) : v.trim();
      if (f.control === "secret" && !config[f.key] && v !== null) delete config[f.key];
    }
    const envOut: EnvWrite[] = env
      .filter((e) => e.name.trim())
      .map((e) => ({ name: e.name.trim(), sensitive: e.sensitive, ...(e.sensitive && !e.value && e.stored ? {} : { value: e.value }) }));
    return { label: label.trim(), accent, config, ...(d?.env ? { env: envOut } : {}) };
  };

  const submit = () => {
    setBusy(true);
    setError("");
    (mode === "remove" && i
      ? removeProvider(src, i)
      : i
        ? writeProvider(src, i, write(), d)
        : createProvider(src, { device, id: theId, driver, ...write(), label: label.trim() }, d)
    ).then(
      (done) => {
        pushToast({
          title: `${mode === "add" ? "Added" : mode === "edit" ? "Saved" : "Removed"} ${i?.label ?? label.trim()}`,
          tone: "success",
        });
        onClose(done ?? undefined);
      },
      (err: unknown) => {
        setError(err instanceof Error ? err.message : "Something went wrong.");
        setBusy(false);
      },
    );
  };

  const close = () => onClose();
  const errorLine = error && (
    <p role="alert" className="pe-error">
      {error}
    </p>
  );
  if (mode === "remove")
    return (
      <Dialog
        open
        onOpenChange={close}
        size="sm"
        title={`Remove ${i?.label ?? ""}?`}
        description={`It stops running on ${device}. Channels that use it move to the next provider.`}
        footer={
          <>
            {errorLine}
            <Button variant="ghost" onClick={close}>
              Cancel
            </Button>
            <Button variant="danger" loading={busy} onClick={submit}>
              Remove provider
            </Button>
          </>
        }
      >
        {null}
      </Dialog>
    );

  const field = (f: ProviderField) => {
    const v = vals[f.key];
    const set = (x: ConfigValue) => setValues((o) => ({ ...o, [f.key]: x }));
    const setS = (x: string | null) => setSecret((o) => ({ ...o, [f.key]: x }));
    const s = secret[f.key];
    const stored = i?.secrets?.[f.key];
    const rows = Array.isArray(v) ? (v.length ? v : [""]) : [v ?? ""];
    const one = {
      inputSize: "sm" as const,
      "aria-label": f.title,
      placeholder: f.placeholder ?? undefined,
      monospace: f.control !== "text",
    };
    return (
      <div key={f.key} className="pe-field">
        <span className="pe-label">
          {f.title}
          {f.required && <span className="pe-req"> *</span>}
        </span>
        {f.control === "select" ? (
          <Select value={String(v ?? "")} onChange={set} options={f.options ?? []} />
        ) : f.control === "args" || f.control === "list" ? (
          <>
            {rows.map((x, n) => (
              <div key={n} className="pe-row">
                <Input
                  {...one}
                  aria-label={`${f.title} ${n + 1}`}
                  value={x}
                  onChange={(e) => set(rows.map((y, k) => (k === n ? e.target.value : y)))}
                />
                <IconButton
                  variant="ghost"
                  aria-label={`Remove ${f.title} ${n + 1}`}
                  icon={<Icon name="x" className="h-4 w-4" />}
                  onClick={() => set(rows.filter((_, k) => k !== n))}
                />
              </div>
            ))}
            <Button
              size="sm"
              variant="ghost"
              className="self-start"
              iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />}
              onClick={() => set([...rows, ""])}
            >
              {f.control === "args" ? "Add argument" : "Add item"}
            </Button>
          </>
        ) : f.control === "secret" && s == null && (s === null || stored?.set) ? (
          <div className="pe-secret">
            <Icon name="lock" className="h-3.5 w-3.5" />
            <span>{s === null ? "Removed when you save" : `Set · ${stored?.hint ?? "••••"}`}</span>
            <Button size="sm" variant="ghost" className="ml-auto" onClick={() => setS("")}>
              Replace
            </Button>
            {s !== null && (
              <Button size="sm" variant="ghost" onClick={() => setS(null)}>
                Clear
              </Button>
            )}
          </div>
        ) : f.control === "secret" ? (
          <Input {...one} type="password" autoComplete="off" value={s ?? ""} onChange={(e) => setS(e.target.value)} />
        ) : (
          <Input {...one} value={String(v ?? "")} onChange={(e) => set(e.target.value)} />
        )}
        <p className="pe-help">{f.help}</p>
      </div>
    );
  };

  const setRow = (n: number, row: Partial<EnvRow>) => setEnv((rows) => rows.map((e, k) => (k === n ? { ...e, ...row } : e)));
  const identity = (
    <div className="pe-form">
      <div className="pe-row pe-end">
        <ProviderBadge instance={{ label, accent, initials: i?.initials ?? initials(label || "?") }} size="md" />
        <Input label="Label" value={label} maxLength={60} placeholder={d?.label} onChange={(e) => setLabel(e.target.value)} />
      </div>
      {mode === "add" && (
        <Input
          label="Instance ID"
          monospace
          value={theId}
          maxLength={64}
          hint="Letters, digits, '-' or '_'"
          error={idProblem || undefined}
          onChange={(e) => setId(e.target.value)}
        />
      )}
      <div className="pe-field">
        <span className="pe-label">Accent colour</span>
        <div className="pe-row" role="radiogroup" aria-label="Accent colour">
          {["", ...ROOM_ICON_PALETTE.map((c) => c.deep)].map((hex) => (
            <button
              key={hex}
              type="button"
              role="radio"
              aria-checked={accent.toLowerCase() === hex.toLowerCase()}
              aria-label={hex || "No accent"}
              className="pe-swatch"
              style={{ backgroundColor: hex || undefined }}
              onClick={() => setAccent(hex)}
            />
          ))}
          <Input
            inputSize="sm"
            monospace
            className="pe-hex"
            aria-label="Accent hex"
            placeholder="#rrggbb"
            value={accent}
            error={badAccent ? "Use #rrggbb" : undefined}
            onChange={(e) => setAccent(e.target.value.trim())}
          />
        </div>
      </div>
    </div>
  );

  const config = (
    <div className="pe-form">
      {fields.filter((f) => shown(f, vals)).map(field)}
      {d?.env && (
        <div className="pe-field" role="group" aria-label="Environment">
          <span className="pe-label">Environment</span>
          {env.length > 0 && (
            <div className="pe-env pe-help">
              <span>Name</span>
              <span>Value</span>
              <span>Sensitive</span>
            </div>
          )}
          {env.map((e, n) => (
            <div key={n} className="pe-env">
              <Input
                inputSize="sm"
                monospace
                aria-label={`Variable ${n + 1} name`}
                placeholder="NAME"
                value={e.name}
                error={(e.name.trim() && envProblem(e.name.trim())) || undefined}
                onChange={(x) => setRow(n, { name: x.target.value })}
              />
              <Input
                inputSize="sm"
                monospace
                type={e.sensitive ? "password" : "text"}
                autoComplete="off"
                aria-label={`Variable ${n + 1} value`}
                placeholder={e.sensitive && e.stored ? "Stored · ••••" : "value"}
                value={e.value}
                onChange={(x) => setRow(n, { value: x.target.value })}
              />
              <Switch
                aria-label={`Variable ${n + 1} sensitive`}
                checked={e.sensitive}
                onCheckedChange={(on) => setRow(n, { sensitive: on })}
              />
              <IconButton
                variant="ghost"
                aria-label={`Remove variable ${n + 1}`}
                icon={<Icon name="x" className="h-4 w-4" />}
                onClick={() => setEnv(env.filter((_, k) => k !== n))}
              />
            </div>
          ))}
          <Button
            size="sm"
            variant="ghost"
            className="self-start"
            iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />}
            onClick={() => setEnv([...env, { name: "", value: "", sensitive: true }])}
          >
            Add variable
          </Button>
          <p className="pe-help">Sensitive values stay on the device and are never shown again.</p>
        </div>
      )}
      {!fields.length && !d?.env && <p className="pe-help">Nothing to set up for this provider.</p>}
    </div>
  );

  const pickLabel = (next: string) => (!label || page.descriptors.some((y) => y.label === label)) && setLabel(next);
  const list = page.descriptors.filter((x) => more || x.featured !== false);
  const pickStep = (
    <div className="pe-form">
      <Select label="Add on" value={device} onChange={setDevice} options={devices.map((x) => ({ value: x, label: x }))} />
      {!devices.length && <p className="pe-help">Pair a device first: providers run on your devices.</p>}
      <div className="pe-cards" role="radiogroup" aria-label="Provider">
        {list.map((x) => {
          const has = !x.multiInstance && onDev.some((y) => y.driver === x.driver);
          return (
            <button
              key={x.driver}
              type="button"
              role="radio"
              aria-checked={driver === x.driver}
              disabled={has}
              className="pe-card"
              onClick={() => {
                setDriver(x.driver);
                pickLabel(x.label);
              }}
            >
              <span className="pe-title">{x.label}</span>
              <span className="pe-help">{has ? "Already on this device." : x.description}</span>
            </button>
          );
        })}
      </div>
      {list.length < page.descriptors.length && (
        <Button size="sm" variant="ghost" className="self-start" onClick={() => setMore(true)}>
          Show more
        </Button>
      )}
      <AcpRegistryPicker
        mode="search"
        src={src}
        device={device}
        installedIds={onDev.map((x) => x.registry?.agentId ?? x.id)}
        onSelectLocal={() => {
          setDriver("acp");
          pickLabel("Local ACP");
          setStep(1);
        }}
        onPickAgent={setTrust}
      />
    </div>
  );

  return (
    <Dialog
      open
      onOpenChange={close}
      size="lg"
      title={mode === "add" ? "Add provider" : `Edit ${i?.label ?? ""}`}
      description={mode === "add" ? undefined : `${d?.label ?? driver} · ${device}`}
      footer={
        <>
          {errorLine}
          {mode === "add" && step > 0 && (
            <Button variant="ghost" onClick={() => setStep(step - 1)}>
              Back
            </Button>
          )}
          {step < 2 ? (
            <Button variant="primary" disabled={!ok[step]} onClick={() => setStep(step + 1)}>
              Next
            </Button>
          ) : (
            <Button variant="primary" loading={busy} disabled={!ok.every(Boolean)} onClick={submit}>
              {mode === "add" ? "Add provider" : "Save"}
            </Button>
          )}
        </>
      }
    >
      {mode === "add" && (
        <ol className="pe-steps" aria-label="Steps">
          {STEPS.map((s, n) => (
            <li key={s} aria-current={n === step ? "step" : undefined} data-done={n < step ? "" : undefined}>
              <span>{n < step ? "✓" : n + 1}</span>
              {s}
            </li>
          ))}
        </ol>
      )}
      {step === 0 ? (
        pickStep
      ) : step === 1 ? (
        identity
      ) : (
        <div className="pe-form">
          {mode === "edit" && identity}
          {config}
        </div>
      )}
    </Dialog>
  );
}
