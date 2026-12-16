import { Component, Fragment, type ErrorInfo, type ReactNode } from "react";
import { Button, EmptyState, Icon } from "@/design-system/index.ts";

export interface RouteErrorBoundaryProps {
  routeLabel?: string;
  onBackToMain: () => void;
  onError?: (error: Error, info: ErrorInfo) => void;
  children: ReactNode;
}

interface RouteErrorBoundaryState {
  error: Error | null;
  retryCount: number;
}

/** Route-scoped React error boundary so an unexpected render failure stays isolated from the workspace shell. */
export class RouteErrorBoundary extends Component<RouteErrorBoundaryProps, RouteErrorBoundaryState> {
  override state: RouteErrorBoundaryState = { error: null, retryCount: 0 };

  static getDerivedStateFromError(error: Error): Partial<RouteErrorBoundaryState> {
    return { error };
  }

  override componentDidCatch(error: Error, info: ErrorInfo): void {
    this.props.onError?.(error, info);
  }

  private handleRetry = (): void => {
    this.setState((prev) => ({ error: null, retryCount: prev.retryCount + 1 }));
  };

  private handleBackToMain = (): void => {
    this.setState((prev) => ({ error: null, retryCount: prev.retryCount + 1 }));
    this.props.onBackToMain();
  };

  override render(): ReactNode {
    const { error, retryCount } = this.state;
    if (error === null) {
      return <Fragment key={retryCount}>{this.props.children}</Fragment>;
    }

    const detail = error.message.trim();
    const title = this.props.routeLabel ? `Couldn't display ${this.props.routeLabel}` : "This view ran into a problem";

    return (
      <div
        data-testid="route-error-boundary"
        role="alert"
        className="flex flex-1 flex-col items-center justify-center overflow-y-auto bg-[var(--eh-bg)] px-6 py-10"
      >
        <EmptyState
          icon={<Icon name="triangle-alert" className="h-5 w-5 text-[var(--eh-danger)]" />}
          title={title}
          description="The rest of your workspace is still available. Try reloading this view or head back to Main."
          action={
            <Button size="sm" variant="primary" iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />} onClick={this.handleRetry}>
              Try again
            </Button>
          }
          secondaryAction={
            <Button
              size="sm"
              variant="secondary"
              iconLeft={<Icon name="arrow-left" className="h-3.5 w-3.5" />}
              onClick={this.handleBackToMain}
            >
              Back to Main
            </Button>
          }
        />
        {detail && (
          <div className="max-w-[460px] truncate rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3 py-1.5 font-mono text-caption text-[var(--eh-text-faint)]">
            {detail}
          </div>
        )}
      </div>
    );
  }
}
