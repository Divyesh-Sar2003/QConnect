import { Component, type ErrorInfo, type ReactNode } from "react";
import { TriangleAlert } from "lucide-react";
import { Button } from "../ui";

/**
 * Keeps a rendering error in one screen from blanking the whole window. The peer
 * stack runs in the Rust core and is not affected: messages keep arriving and are
 * shown again after a reload.
 */
export class ErrorBoundary extends Component<{ children: ReactNode }, { error: Error | null }> {
  state: { error: Error | null } = { error: null };

  static getDerivedStateFromError(error: Error) {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error("render error", error, info.componentStack);
  }

  render() {
    const { error } = this.state;
    if (!error) return this.props.children;
    return (
      <div className="h-full w-full flex flex-col items-center justify-center text-center p-10 gap-3">
        <TriangleAlert size={36} className="text-warning" />
        <h2 className="text-base font-semibold">This screen could not be shown</h2>
        <p className="text-sm text-muted max-w-md">
          Nothing was lost: messages are stored and synchronized by the background service, which is still running.
        </p>
        <pre className="max-w-xl text-[12px] text-faint whitespace-pre-wrap selectable">{error.message}</pre>
        <div className="flex gap-2">
          <Button onClick={() => this.setState({ error: null })}>Try again</Button>
          <Button variant="primary" onClick={() => window.location.reload()}>
            Reload the window
          </Button>
        </div>
      </div>
    );
  }
}
