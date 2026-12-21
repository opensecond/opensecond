import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CompatibilityBanner } from "./CompatibilityBanner.tsx";

afterEach(cleanup);

describe("CompatibilityBanner", () => {
  it("says nothing while the two work together", () => {
    const { container } = render(<CompatibilityBanner compatibility="ok" onOpenUpdatesPane={vi.fn()} />);
    expect(container).toBeEmptyDOMElement();
  });

  it("asks for this app's update, and opens Updates, once the server no longer serves it", async () => {
    const open = vi.fn();
    render(<CompatibilityBanner compatibility="client_too_old" onOpenUpdatesPane={open} />);
    expect(screen.getByRole("status")).toHaveTextContent("Update required: your server needs a newer version of this app.");
    await userEvent.click(screen.getByRole("button", { name: "Check for updates" }));
    expect(open).toHaveBeenCalledOnce();
  });

  it("asks for the server's update when this app no longer reads it", () => {
    render(<CompatibilityBanner compatibility="server_too_old" onOpenUpdatesPane={vi.fn()} />);
    expect(screen.getByRole("status")).toHaveTextContent("this app needs a newer OpenSecond on the computer your server runs on.");
    expect(screen.queryByRole("button")).toBeNull();
  });
});
