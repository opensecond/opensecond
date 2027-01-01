import { useMemo, useState } from "react";
import { ScrollView, View } from "react-native";
import { EXTENSION_CATEGORIES, extensionCategoryFor, type ExtensionCategoryId } from "@opensecond/client-api/endpoints/plugins";
import type { PluginDescriptor } from "@opensecond/api-types";
import { usePlugins, useSetBuiltinPluginEnabled } from "@/state/queries";
import { useTheme } from "@/theme";
import { ListRow, PickChip, Section, Text, Toggle } from "@/ui";
import { SearchField } from "./FloatingPage";

type ExtensionFilter = "all" | "enabled" | ExtensionCategoryId;

const ESSENTIAL_IDS = new Set(["onboarding", "memory", "compact", "theme"]);

/**
 * Settings -> Extensions on Mobile: lists official built-in extensions grouped by category with
 * search, category filters, and live switches backed by `PATCH /api/plugins/builtin/{id}`.
 */
export function ExtensionsSection() {
  const { spacing } = useTheme();
  const page = usePlugins();
  const toggleMutation = useSetBuiltinPluginEnabled();
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<ExtensionFilter>("all");

  const builtinPlugins = useMemo(
    () => (page.data?.plugins ?? []).filter((plugin) => (plugin.source ?? "builtin") === "builtin"),
    [page.data?.plugins],
  );
  const enabledCount = useMemo(() => builtinPlugins.filter((p) => p.enabled).length, [builtinPlugins]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return builtinPlugins.filter((plugin) => {
      if (filter === "enabled" && !plugin.enabled) return false;
      if (filter !== "all" && filter !== "enabled" && extensionCategoryFor(plugin.id) !== filter) return false;
      if (!q) return true;
      return plugin.name.toLowerCase().includes(q) || plugin.id.toLowerCase().includes(q) || plugin.description.toLowerCase().includes(q);
    });
  }, [builtinPlugins, filter, query]);

  const grouped = useMemo(() => {
    const byCategory = new Map<ExtensionCategoryId, PluginDescriptor[]>();
    for (const plugin of filtered) {
      const cat = extensionCategoryFor(plugin.id);
      const list = byCategory.get(cat) ?? [];
      list.push(plugin);
      byCategory.set(cat, list);
    }
    return EXTENSION_CATEGORIES.map((meta) => ({
      meta,
      items: (byCategory.get(meta.id) ?? []).sort((a, b) => Number(b.enabled) - Number(a.enabled) || a.name.localeCompare(b.name)),
    })).filter((group) => group.items.length > 0);
  }, [filtered]);

  const busyId = toggleMutation.isPending ? toggleMutation.variables?.id : null;

  if (page.isPending) return <ListRow title="Loading extensions…" />;
  if (page.isError) return <ListRow title={`Can't load extensions: ${page.error.message}`} destructive />;

  const filterOptions: { id: ExtensionFilter; label: string }[] = [
    { id: "all", label: `All (${builtinPlugins.length})` },
    { id: "enabled", label: `Enabled (${enabledCount})` },
    ...EXTENSION_CATEGORIES.map((cat) => ({ id: cat.id, label: cat.label })),
  ];

  return (
    <View style={{ gap: spacing.md }}>
      <SearchField
        testID="extensions-search"
        value={query}
        onChangeText={setQuery}
        placeholder="Search extensions (Tasks, Calendar, Diary…)"
        accessibilityLabel="Search extensions"
      />

      <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={{ gap: spacing.xs }}>
        {filterOptions.map((item) => (
          <PickChip
            key={item.id}
            label={item.label}
            accessibilityLabel={`Filter by ${item.label}`}
            selected={filter === item.id}
            onPress={() => setFilter(item.id)}
          />
        ))}
      </ScrollView>

      {toggleMutation.isError ? (
        <Text variant="footnote" tone="danger">
          {toggleMutation.error.message}
        </Text>
      ) : null}

      {grouped.length === 0 ? (
        <Section title="Extensions">
          <ListRow title="No extensions match that filter" subtitle="Clear your search or switch back to All." />
        </Section>
      ) : (
        grouped.map(({ meta, items }) => (
          <Section key={meta.id} title={meta.label} count={items.length} footer={meta.description}>
            {items.map((plugin) => {
              const essentialTag = ESSENTIAL_IDS.has(plugin.id) ? " · Essential" : "";
              const subtitle = `${plugin.description}${essentialTag}`;
              return (
                <ListRow
                  key={plugin.id}
                  title={plugin.name}
                  subtitle={subtitle}
                  trailing={
                    <Toggle
                      value={plugin.enabled}
                      disabled={busyId === plugin.id}
                      label={`Toggle ${plugin.name}`}
                      onChange={(enabled) => toggleMutation.mutate({ id: plugin.id, enabled })}
                    />
                  }
                />
              );
            })}
          </Section>
        ))
      )}

      <Text variant="footnote" tone="secondary">
        Changes apply immediately without restarting your Home server. Turning an extension off hides its tools and screens while keeping
        your stored data safe.
      </Text>
    </View>
  );
}
