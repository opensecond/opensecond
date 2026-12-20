import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ThemeProvider } from "@/design-system/index.ts";
import { SettledInBanner } from "./SettledInBanner.tsx";

afterEach(() => cleanup());

function renderBanner(name?: string) {
  return render(
    <ThemeProvider>
      <SettledInBanner name={name ?? null} />
      <textarea data-testid="composer-input" aria-label="Message" />
    </ThemeProvider>,
  );
}

describe("SettledInBanner", () => {
  it("greets by name and says the teammates are settled in", () => {
    renderBanner("Alex");
    expect(screen.getByRole("heading", { name: /Good (morning|evening), Alex — your teammates are settled in/ })).toBeInTheDocument();
    expect(screen.getByTestId("first-chat-settled")).toHaveTextContent("They’ll come to you when something needs you.");
  });

  it("folds away when the message box is clicked", () => {
    renderBanner();
    expect(screen.getByTestId("first-chat-settled")).not.toHaveAttribute("data-folded");
    fireEvent.focusIn(screen.getByTestId("composer-input"));
    expect(screen.getByTestId("first-chat-settled")).toHaveAttribute("data-folded", "true");
  });

  it("folds away with its close button", () => {
    renderBanner();
    fireEvent.click(screen.getByRole("button", { name: "Close the greeting" }));
    expect(screen.getByTestId("first-chat-settled")).toHaveAttribute("data-folded", "true");
  });
});
