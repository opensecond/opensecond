import { Component, Fragment, type ErrorInfo, type ReactNode } from "react";
import { Pressable, StyleSheet, Text, View } from "react-native";
import { logError } from "@/log";

export interface PluginErrorBoundaryProps {
  readonly pluginId: string;
  readonly pluginName: string;
  readonly slotId: string;
  readonly inline?: boolean;
  readonly onError?: (error: Error, info: ErrorInfo) => void;
  readonly children?: ReactNode;
}

interface PluginErrorBoundaryState {
  readonly error: Error | null;
  readonly retryCount: number;
}

/** Fault-isolating React Native error boundary wrapping each mounted plugin UI slot. */
export class PluginErrorBoundary extends Component<PluginErrorBoundaryProps, PluginErrorBoundaryState> {
  override state: PluginErrorBoundaryState = { error: null, retryCount: 0 };

  static getDerivedStateFromError(error: Error): Partial<PluginErrorBoundaryState> {
    return { error };
  }

  override componentDidCatch(error: Error, info: ErrorInfo): void {
    logError(`plugin:${this.props.pluginId}:${this.props.slotId}`, error);
    this.props.onError?.(error, info);
  }

  private handleRetry = (): void => {
    this.setState((prev) => ({ error: null, retryCount: prev.retryCount + 1 }));
  };

  override render(): ReactNode {
    const { error, retryCount } = this.state;
    if (error === null) {
      return <Fragment key={retryCount}>{this.props.children}</Fragment>;
    }

    const { pluginId, pluginName, slotId, inline = false } = this.props;
    const errorTestId = `plugin-slot-error-${pluginId}-${slotId}`;
    const retryTestId = `plugin-slot-retry-${pluginId}-${slotId}`;
    const message = error.message || "Unexpected plugin error";

    if (inline) {
      return (
        <View testID={errorTestId} accessibilityRole="alert" style={styles.inlineContainer}>
          <Text style={styles.inlineTitle} numberOfLines={1}>
            {pluginName} error
          </Text>
          <Pressable
            testID={retryTestId}
            accessibilityRole="button"
            accessibilityLabel={`Retry ${pluginName}`}
            hitSlop={6}
            onPress={this.handleRetry}
          >
            <Text style={styles.retryText}>Retry</Text>
          </Pressable>
        </View>
      );
    }

    return (
      <View testID={errorTestId} accessibilityRole="alert" style={styles.blockContainer}>
        <View style={styles.blockHeader}>
          <Text style={styles.blockTitle} numberOfLines={1}>
            {pluginName} failed to render
          </Text>
          <Pressable
            testID={retryTestId}
            accessibilityRole="button"
            accessibilityLabel={`Retry ${pluginName}`}
            hitSlop={6}
            onPress={this.handleRetry}
          >
            <Text style={styles.retryText}>Retry</Text>
          </Pressable>
        </View>
        <Text style={styles.messageText} numberOfLines={2}>
          {message}
        </Text>
      </View>
    );
  }
}

const styles = StyleSheet.create({
  inlineContainer: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    borderWidth: 1,
    borderColor: "rgba(217, 56, 56, 0.45)",
    backgroundColor: "rgba(217, 56, 56, 0.10)",
    borderRadius: 8,
    paddingHorizontal: 8,
    paddingVertical: 4,
  },
  inlineTitle: {
    color: "#B42318",
    fontSize: 12,
    fontWeight: "600",
  },
  blockContainer: {
    gap: 4,
    borderWidth: 1,
    borderColor: "rgba(217, 56, 56, 0.45)",
    backgroundColor: "rgba(217, 56, 56, 0.08)",
    borderRadius: 10,
    paddingHorizontal: 12,
    paddingVertical: 8,
  },
  blockHeader: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 8,
  },
  blockTitle: {
    flex: 1,
    color: "#B42318",
    fontSize: 13,
    fontWeight: "600",
  },
  retryText: {
    color: "#B42318",
    fontSize: 12,
    fontWeight: "600",
    textDecorationLine: "underline",
  },
  messageText: {
    color: "#7A271A",
    fontSize: 12,
  },
});
