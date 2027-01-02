import { useSyncExternalStore, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { useTheme, type CastRole } from "@/theme";
import { CAST_COLORS, SUN } from "@/theme/warm";
import { castLabel, type CastState } from "./coreCast";
import { Text } from "./Text";

export interface TeammateAvatarProps {
  role: CastRole;
  /** The avatar's name, for screen readers and monogram initials. */
  name: string;
  state?: CastState;
  /** Outer square size in points. */
  size?: number;
  /** Whether this avatar represents the lead/main assistant. */
  lead?: boolean;
  /** Optional framing hint preserved for compatibility with plugin-injected avatar renderers. */
  frame?: "native" | "inset";
  testID?: string;
}

export type ExternalAvatarRenderer = (props: TeammateAvatarProps) => ReactNode;

let externalRenderer: ExternalAvatarRenderer | null = null;
const listeners = new Set<() => void>();

/**
 * Plugin socket: allows an optional extension (such as `@opensecond/ext-agents`) to provide rich
 * character avatars while enabled, while keeping Core 100% free of bot-icon packages.
 */
export function registerExternalAvatarRenderer(renderer: ExternalAvatarRenderer | null): () => void {
  externalRenderer = renderer;
  for (const listener of listeners) listener();
  return () => {
    if (externalRenderer === renderer) {
      externalRenderer = null;
      for (const listener of listeners) listener();
    }
  };
}

function subscribeExternalRenderer(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function getExternalRenderer(): ExternalAvatarRenderer | null {
  return externalRenderer;
}

function monogramOf(name: string): string {
  const words = name
    .trim()
    .split(/[\s_-]+/)
    .filter(Boolean);
  if (words.length === 0) return "A";
  if (words.length === 1) return [...words[0]!][0]?.toUpperCase() || "A";
  return `${[...words[0]!][0] ?? ""}${[...words[1]!][0] ?? ""}`.toUpperCase() || "A";
}

/**
 * Lightweight neutral Core avatar disc (monogram on a soft accent disc, with optional waiting dot).
 * When the optional `agents` extension is enabled, delegates to its registered character renderer.
 */
export function TeammateAvatar(props: TeammateAvatarProps) {
  const custom = useSyncExternalStore(subscribeExternalRenderer, getExternalRenderer, getExternalRenderer);
  const { colors, scheme, warm } = useTheme();
  if (custom) {
    const rendered = custom(props);
    if (rendered !== null && rendered !== undefined) return <>{rendered}</>;
  }
  const { role, name, state = "idle", size = 40, testID } = props;
  const asleep = state === "sleep";
  const discColor = warm?.cast?.[role] ?? CAST_COLORS[scheme][role] ?? colors.accent;
  const bg = asleep ? colors.surfaceL3 : discColor;
  const ink = asleep ? colors.textTertiary : "#1C1712";
  const initials = monogramOf(name);
  const fontSize = Math.max(9, Math.round(size * (initials.length > 1 ? 0.36 : 0.44)));
  const dotSize = Math.max(7, Math.round(size * 0.24));

  return (
    <View
      testID={testID}
      accessible
      accessibilityRole="image"
      accessibilityLabel={castLabel(name, state)}
      style={[
        styles.disc,
        {
          width: size,
          height: size,
          borderRadius: size / 2,
          backgroundColor: bg,
          opacity: asleep ? 0.6 : 1,
        },
      ]}
    >
      <Text
        allowFontScaling={false}
        style={{
          color: ink,
          fontSize,
          lineHeight: Math.round(fontSize * 1.15),
          fontWeight: "700",
          letterSpacing: initials.length > 1 ? -0.3 : 0,
        }}
      >
        {initials}
      </Text>
      {state === "waiting" ? (
        <View
          style={[
            styles.dot,
            {
              width: dotSize,
              height: dotSize,
              borderRadius: dotSize / 2,
              backgroundColor: warm?.sun ?? SUN,
              borderColor: colors.background,
            },
          ]}
        />
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  disc: {
    alignItems: "center",
    justifyContent: "center",
    position: "relative",
  },
  dot: {
    position: "absolute",
    right: -1,
    bottom: -1,
    borderWidth: 1.5,
  },
});
