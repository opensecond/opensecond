import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import type { Compatibility } from "@/api";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

vi.mock("react-native", () => ({ Linking: { openURL: vi.fn(async () => undefined) } }));
vi.mock("@/config", () => ({ OPENSECOND_DOWNLOAD_URL: "https://example.com/download" }));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/theme", () => ({ useTheme: () => ({ colors: {} }) }));
vi.mock("@/ui", () => ({ Button: ({ label }: { label: string }) => <button>{label}</button> }));
vi.mock("@/features/chat/Banners", () => ({
  Banner: ({ title, detail, action }: { title: string; detail: string; action?: ReactNode }) => (
    <section>
      <b>{title}</b>
      <p>{detail}</p>
      {action}
    </section>
  ),
}));

const { UpdateNotice } = await import("./UpdateNotice");
const draw = (compatibility: Compatibility) => renderToStaticMarkup(<UpdateNotice compatibility={compatibility} />);

describe("UpdateNotice", () => {
  it("says nothing while the two work together", () => {
    expect(draw("ok")).toBe("");
  });

  it("says which of the two to update", () => {
    const app = draw("client_too_old");
    expect(app).toContain("Update required");
    expect(app).toContain("newer version of this app");
    expect(app).not.toContain("<button>");
    const server = draw("server_too_old");
    expect(server).toContain("Update required");
    expect(server).toContain("newer OpenSecond on your computer");
    expect(server).toContain("<button>Download</button>");
  });
});
