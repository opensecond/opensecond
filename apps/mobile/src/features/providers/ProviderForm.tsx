import { useState } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import type { ConfigValue, ProviderDescriptor, ProviderField, ProviderInstance } from "@/api";
import { minTap, useTheme } from "@/theme";
import { Button, Icon, PickChip, Section, Text, TextField, Toggle } from "@/ui";
import { accentSwatches, badgeInk, sameAccent } from "./badge";
import { newEnvRow, rowsOf, secretLine, textOf, visibleFields, type EnvRow, type ProviderDraft } from "./form";

/** The wizard's steps, in order. */
export const wizardSteps = ["Provider", "Identity", "Config"] as const;

/** "1 Provider · 2 Identity · 3 Config", the step in force in the accent and the ones done checked. */
export function Stepper({ step }: { step: number }) {
  const { colors, radius, spacing } = useTheme();
  return (
    <View
      style={[styles.line, { gap: spacing.xs, justifyContent: "center" }]}
      accessible
      accessibilityLabel={`Step ${step + 1} of ${wizardSteps.length}: ${wizardSteps[step]}`}
    >
      {wizardSteps.map((name, i) => {
        const on = i === step;
        const done = i < step;
        return (
          <View key={name} style={[styles.line, { gap: spacing.xs }]}>
            {i > 0 ? <View style={{ width: 14, height: 1, backgroundColor: colors.border }} /> : null}
            <View
              style={[
                styles.stepDot,
                {
                  borderRadius: radius.pill,
                  backgroundColor: on ? colors.accent : done ? colors.accentSoft : colors.surfaceRaised,
                  borderColor: on ? colors.accent : colors.border,
                },
              ]}
            >
              {done ? (
                <Icon name="checkmark" size={12} color={colors.accent} />
              ) : (
                <Text variant="caption" weight="700" style={{ color: on ? colors.onAccent : colors.textSecondary }}>
                  {String(i + 1)}
                </Text>
              )}
            </View>
            <Text variant="footnote" weight={on ? "600" : undefined} tone={on ? "primary" : "secondary"}>
              {name}
            </Text>
          </View>
        );
      })}
    </View>
  );
}

/** A field's label: its title, a required mark, and its help under it. */
function FieldLabel({ field }: { field: Pick<ProviderField, "title" | "help" | "required"> }) {
  const { spacing } = useTheme();
  return (
    <View style={{ gap: 2, marginBottom: spacing.xs }}>
      <Text variant="footnote" weight="600">
        {field.title}
        {field.required ? (
          <Text variant="footnote" tone="danger" accessibilityLabel="required">
            {" *"}
          </Text>
        ) : null}
      </Text>
      {field.help ? (
        <Text variant="caption" tone="secondary">
          {field.help}
        </Text>
      ) : null}
    </View>
  );
}

/** None, then each accent, the one in use ringed, then a hex box for any other. `""` is none. */
export function AccentPicker({ value, onChange }: { value: string; onChange: (accent: string) => void }) {
  const { colors, spacing } = useTheme();
  const [typed, setTyped] = useState<string | null>(null);
  const size = 34;
  const none = value === "";
  return (
    <View style={{ gap: spacing.sm }}>
      <View style={[styles.line, { gap: spacing.sm, flexWrap: "wrap" }]} accessibilityRole="radiogroup" accessibilityLabel="Accent colour">
        <Pressable
          onPress={() => {
            setTyped(null);
            onChange("");
          }}
          accessibilityRole="radio"
          accessibilityState={{ checked: none }}
          accessibilityLabel="No colour"
          style={[
            styles.swatch,
            {
              width: size,
              height: size,
              borderRadius: size / 2,
              backgroundColor: colors.surfaceRaised,
              borderColor: none ? colors.accent : colors.border,
              borderWidth: none ? 2 : 1,
            },
          ]}
        >
          <Icon name="close" size={14} color={colors.textSecondary} />
        </Pressable>
        {accentSwatches.map((hex) => {
          const on = sameAccent(value, hex);
          return (
            <Pressable
              key={hex}
              onPress={() => {
                setTyped(null);
                onChange(hex);
              }}
              accessibilityRole="radio"
              accessibilityState={{ checked: on }}
              accessibilityLabel={`Colour ${hex}`}
              style={[
                styles.swatch,
                {
                  width: size,
                  height: size,
                  borderRadius: size / 2,
                  backgroundColor: hex,
                  borderColor: on ? colors.accent : "transparent",
                  borderWidth: 2,
                },
              ]}
            >
              {on ? <Icon name="checkmark" size={16} color={badgeInk(hex)} /> : null}
            </Pressable>
          );
        })}
      </View>
      <TextField
        value={typed ?? value}
        onChangeText={(text) => {
          setTyped(text);
          onChange(text);
        }}
        placeholder="#RRGGBB"
        autoCapitalize="characters"
        autoCorrect={false}
        maxLength={7}
        accessibilityLabel="Accent colour, hex"
      />
    </View>
  );
}

/** The Identity step: label, instance id (with its hint, or what's wrong), and accent. */
export function IdentityFields({
  draft,
  onChange,
  id,
  idProblem,
  idEditable,
  labelProblem,
  accentProblem,
}: {
  draft: ProviderDraft;
  onChange: (next: Partial<ProviderDraft>) => void;
  /** The id in force: typed, or derived from the label. */
  id: string;
  idProblem: string | null;
  /** False on edit: an instance's id never changes. */
  idEditable: boolean;
  labelProblem: string | null;
  accentProblem: string | null;
}) {
  const { spacing } = useTheme();
  return (
    <Section title="Identity" footer="The label and colour can change later; the id can't: sessions and settings name it by it.">
      <View key="label" style={{ padding: spacing.md }}>
        <FieldLabel field={{ title: "Label", help: "Its name in the apps.", required: true }} />
        <TextField
          value={draft.label}
          onChangeText={(label) => onChange({ label })}
          maxLength={60}
          autoCorrect={false}
          accessibilityLabel="Label"
        />
        {labelProblem ? (
          <Text variant="footnote" tone="warning" style={{ marginTop: spacing.xs }}>
            {labelProblem}
          </Text>
        ) : null}
      </View>
      <View key="id" style={{ padding: spacing.md }}>
        <FieldLabel
          field={{ title: "Instance ID", help: idEditable ? "Made from the label until you type one." : "", required: idEditable }}
        />
        <TextField
          value={id}
          onChangeText={(text) => onChange({ id: text })}
          editable={idEditable}
          autoCapitalize="none"
          autoCorrect={false}
          maxLength={64}
          accessibilityLabel="Instance ID"
          style={idEditable ? undefined : { opacity: 0.6 }}
        />
        <Text variant="caption" tone={idProblem ? "warning" : "secondary"} style={{ marginTop: spacing.xs }}>
          {idProblem ?? "Letters, digits, '-' or '_'"}
        </Text>
      </View>
      <View key="accent" style={{ padding: spacing.md }}>
        <FieldLabel field={{ title: "Accent colour", help: "Its badge's colour; none keeps it neutral.", required: false }} />
        <AccentPicker value={draft.accent} onChange={(accent) => onChange({ accent })} />
        {accentProblem ? (
          <Text variant="footnote" tone="warning" style={{ marginTop: spacing.xs }}>
            {accentProblem}
          </Text>
        ) : null}
      </View>
    </Section>
  );
}

/** Rows of words or arguments, one per row, each with its × and an Add row button. */
function ListRows({
  field,
  value,
  onChange,
}: {
  field: ProviderField;
  value: ConfigValue | undefined;
  onChange: (rows: string[]) => void;
}) {
  const { colors, spacing } = useTheme();
  const rows = rowsOf(value);
  return (
    <View style={{ gap: spacing.xs }}>
      {rows.map((row, i) => (
        <View key={i} style={[styles.line, { gap: spacing.xs }]}>
          <TextField
            value={row}
            onChangeText={(text) => onChange(rows.map((r, j) => (j === i ? text : r)))}
            placeholder={field.placeholder ?? undefined}
            autoCapitalize="none"
            autoCorrect={false}
            accessibilityLabel={`${field.title}, row ${i + 1}`}
            style={styles.grow}
          />
          <Pressable
            onPress={() => onChange(rows.filter((_, j) => j !== i))}
            accessibilityRole="button"
            accessibilityLabel={`Remove row ${i + 1} of ${field.title}`}
            hitSlop={6}
            style={styles.iconButton}
          >
            <Icon name="remove-circle-outline" size={22} color={colors.danger} />
          </Pressable>
        </View>
      ))}
      <Pressable
        onPress={() => onChange([...rows, ""])}
        accessibilityRole="button"
        accessibilityLabel={`Add a row to ${field.title}`}
        style={({ pressed }) => [styles.line, { gap: spacing.xs, minHeight: minTap - 8, opacity: pressed ? 0.6 : 1 }]}
      >
        <Icon name="add-circle-outline" size={18} color={colors.accent} />
        <Text variant="footnote" weight="600" tone="accent">
          {field.control === "args" ? "Add argument" : "Add row"}
        </Text>
      </Pressable>
    </View>
  );
}

/**
 * A write-only secret: a password box that is always empty when the form opens. Editing, it says whether one is set
 * ("Set · sk-a••••"), and offers to remove it; anything typed replaces it.
 */
function SecretInput({
  field,
  draft,
  instance,
  onChange,
}: {
  field: ProviderField;
  draft: ProviderDraft;
  instance?: ProviderInstance;
  onChange: (next: Partial<ProviderDraft>) => void;
}) {
  const { spacing } = useTheme();
  const stored = instance?.secrets?.[field.key];
  const clearing = draft.clearSecrets.includes(field.key);
  const typed = draft.secrets[field.key] ?? "";
  return (
    <View style={{ gap: spacing.xs }}>
      {instance ? (
        <View style={[styles.line, { gap: spacing.sm }]}>
          <Text variant="footnote" tone={stored?.set && !clearing ? "secondary" : "tertiary"} style={styles.grow}>
            {clearing ? "Removed when you save" : secretLine(stored)}
          </Text>
          {stored?.set ? (
            <Button
              label={clearing ? "Keep" : "Remove"}
              variant="plain"
              onPress={() =>
                onChange({
                  clearSecrets: clearing ? draft.clearSecrets.filter((k) => k !== field.key) : [...draft.clearSecrets, field.key],
                  secrets: { ...draft.secrets, [field.key]: "" },
                })
              }
            />
          ) : null}
        </View>
      ) : null}
      <TextField
        value={typed}
        onChangeText={(text) =>
          onChange({ secrets: { ...draft.secrets, [field.key]: text }, clearSecrets: draft.clearSecrets.filter((k) => k !== field.key) })
        }
        secureTextEntry
        textContentType="password"
        autoComplete="off"
        autoCapitalize="none"
        autoCorrect={false}
        placeholder={stored?.set ? "Type a new one to replace it" : (field.placeholder ?? "")}
        accessibilityLabel={field.title}
      />
      <Text variant="caption" tone="tertiary">
        Stored on the device only.
      </Text>
    </View>
  );
}

/** One field, by its control: a line, a path, rows, a secret, or a select's chips. */
function ConfigField({
  field,
  draft,
  instance,
  onChange,
}: {
  field: ProviderField;
  draft: ProviderDraft;
  instance?: ProviderInstance;
  onChange: (next: Partial<ProviderDraft>) => void;
}) {
  const { spacing } = useTheme();
  const set = (value: ConfigValue) => onChange({ config: { ...draft.config, [field.key]: value } });
  let control;
  switch (field.control) {
    case "secret":
      control = <SecretInput field={field} draft={draft} instance={instance} onChange={onChange} />;
      break;
    case "args":
    case "list":
      control = <ListRows field={field} value={draft.config[field.key]} onChange={set} />;
      break;
    case "select":
      control = (
        <View style={[styles.line, { gap: spacing.xs, flexWrap: "wrap" }]} accessibilityRole="radiogroup" accessibilityLabel={field.title}>
          {(field.options ?? []).map((o) => (
            <PickChip
              key={o.value}
              label={o.label}
              selected={textOf(draft.config[field.key]) === o.value}
              check
              onPress={() => set(o.value)}
              accessibilityLabel={`${field.title}: ${o.label}`}
            />
          ))}
        </View>
      );
      break;
    default:
      control = (
        <TextField
          value={textOf(draft.config[field.key])}
          onChangeText={set}
          placeholder={field.placeholder ?? undefined}
          autoCapitalize="none"
          autoCorrect={false}
          accessibilityLabel={field.title}
        />
      );
  }
  return (
    <View style={{ padding: spacing.md }}>
      <FieldLabel field={field} />
      {control}
    </View>
  );
}

/** The Config step: every field showing, from the descriptor, then its Environment when the driver takes one. */
export function ConfigFields({
  descriptor,
  draft,
  instance,
  onChange,
}: {
  descriptor: ProviderDescriptor;
  draft: ProviderDraft;
  instance?: ProviderInstance;
  onChange: (next: Partial<ProviderDraft>) => void;
}) {
  const { spacing } = useTheme();
  const fields = visibleFields(descriptor, draft.config);
  return (
    <View style={{ gap: spacing.lg }}>
      {fields.length > 0 ? (
        <Section title="Configuration" footer="* required">
          {fields.map((f) => (
            <ConfigField key={f.key} field={f} draft={draft} instance={instance} onChange={onChange} />
          ))}
        </Section>
      ) : (
        <Text tone="secondary" style={{ paddingHorizontal: spacing.xs }}>
          {`${descriptor.label} needs nothing more.`}
        </Text>
      )}
      {descriptor.env ? <EnvFields rows={draft.env} onChange={(env) => onChange({ env })} /> : null}
    </View>
  );
}

/** The Environment: rows of name, value and a Sensitive switch (on by default); a sensitive value is write-only. */
export function EnvFields({ rows, onChange }: { rows: EnvRow[]; onChange: (rows: EnvRow[]) => void }) {
  const { colors, spacing } = useTheme();
  const set = (key: string, next: Partial<EnvRow>) => onChange(rows.map((r) => (r.key === key ? { ...r, ...next } : r)));
  return (
    <Section title="Environment" footer="Sensitive values go to the device's secret store and are never shown again.">
      {[
        ...rows.map((row, i) => (
          <View key={row.key} style={{ padding: spacing.md, gap: spacing.xs }}>
            <View style={[styles.line, { gap: spacing.xs }]}>
              <TextField
                value={row.name}
                onChangeText={(name) => set(row.key, { name })}
                placeholder="NAME"
                autoCapitalize="characters"
                autoCorrect={false}
                accessibilityLabel={`Variable ${i + 1}, name`}
                style={styles.grow}
              />
              <Pressable
                onPress={() => onChange(rows.filter((r) => r.key !== row.key))}
                accessibilityRole="button"
                accessibilityLabel={`Remove variable ${row.name || i + 1}`}
                hitSlop={6}
                style={styles.iconButton}
              >
                <Icon name="remove-circle-outline" size={22} color={colors.danger} />
              </Pressable>
            </View>
            <TextField
              value={row.value}
              onChangeText={(value) => set(row.key, { value })}
              placeholder={row.sensitive && row.stored?.set ? `${secretLine(row.stored)} · type to replace` : "Value"}
              secureTextEntry={row.sensitive}
              autoCapitalize="none"
              autoCorrect={false}
              accessibilityLabel={`Variable ${row.name || i + 1}, value`}
            />
            <View style={[styles.line, { gap: spacing.sm }]}>
              <Text variant="footnote" tone="secondary" style={styles.grow}>
                Sensitive
              </Text>
              <Toggle
                value={row.sensitive}
                onChange={(sensitive) => set(row.key, { sensitive, value: "", stored: undefined })}
                label={`Variable ${row.name || i + 1}: sensitive`}
              />
            </View>
          </View>
        )),
        <Pressable
          key="add"
          onPress={() => onChange([...rows, newEnvRow()])}
          accessibilityRole="button"
          accessibilityLabel="Add a variable"
          style={({ pressed }) => [styles.line, { gap: spacing.sm, padding: spacing.md, minHeight: minTap, opacity: pressed ? 0.6 : 1 }]}
        >
          <Icon name="add-circle-outline" size={20} color={colors.accent} />
          <Text weight="600" tone="accent">
            Add variable
          </Text>
        </Pressable>,
      ]}
    </Section>
  );
}

/** The problems a step has, in words, one under another. */
export function Problems({ lines }: { lines: string[] }) {
  const { spacing } = useTheme();
  if (lines.length === 0) return null;
  return (
    <View style={{ gap: 2, paddingHorizontal: spacing.xs }} accessibilityLiveRegion="polite">
      {lines.map((line) => (
        <Text key={line} variant="footnote" tone="warning">
          {line}
        </Text>
      ))}
    </View>
  );
}

const styles = StyleSheet.create({
  line: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1 },
  swatch: { alignItems: "center", justifyContent: "center" },
  stepDot: { width: 22, height: 22, alignItems: "center", justifyContent: "center", borderWidth: 1 },
  iconButton: { width: 36, height: 36, alignItems: "center", justifyContent: "center" },
});
