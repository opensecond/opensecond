import { describe, expect, it } from "vitest";
import type {
  CreateOpsReportResponse,
  OpsConfigResponse,
  OpsReportListResponse,
  OpsReportPreviewResponse,
  UpdateOpsReportStatusResponse,
} from "@/api";
import { fakeApi, json } from "@/test/fakes";

describe("ops endpoints", () => {
  it("delegates config, preview, listReports, createReport, and updateStatus", async () => {
    const { server, api } = fakeApi();
    const config: OpsConfigResponse = { configured: true, targetRoomId: 9, targetRoomName: "ops" };
    const preview: OpsReportPreviewResponse = {
      contextCount: 1,
      previewDigest: "cd".repeat(32),
      source: {
        messageId: 42,
        roomId: 3,
        roomName: "general",
        roomKind: "ongoing",
        spaceId: 1,
        spaceName: "Personal",
        authorKind: "assistant",
        authorLabel: "Assistant",
        deepLink: "opensecond://room/3/msg/42",
        excerpt: "redacted",
        messageAt: "2026-12-27T10:00:00.000Z",
      },
      targetRoomId: 9,
      targetRoomName: "ops",
    };
    const reports: OpsReportListResponse = { reports: [] };
    const created = { ok: true, reportId: 11, alreadyReported: false } as CreateOpsReportResponse;
    const updated = { ok: true, reportId: 11, status: "investigating" } as UpdateOpsReportStatusResponse;

    server.on("GET", "/api/plugins/ops/config", () => json(200, config));
    server.on("PUT", "/api/plugins/ops/config", () => json(200, config));
    server.on("GET", "/api/plugins/ops/preview/42", () => json(200, preview));
    server.on("GET", "/api/plugins/ops/reports", () => json(200, reports));
    server.on("POST", "/api/plugins/ops/reports", () => json(201, created));
    server.on("PATCH", "/api/plugins/ops/reports/11", () => json(200, updated));

    expect(await api.ops.config()).toEqual(config);
    expect(await api.ops.setConfig({ targetRoomId: 9 })).toEqual(config);
    expect(await api.ops.preview(42)).toEqual(preview);
    expect(await api.ops.listReports()).toEqual(reports);
    expect(await api.ops.listReports({ limit: 20, messageId: 42 })).toEqual(reports);
    expect(await api.ops.createReport({ messageId: 42, note: "Timeout", includeContext: true, previewDigest: "cd".repeat(32) })).toEqual(
      created,
    );
    expect(await api.ops.updateStatus(11, { status: "investigating", pickedUpBy: "ops" })).toEqual(updated);

    expect(server.to("/api/plugins/ops/config").map((r) => r.method)).toEqual(["GET", "PUT"]);
    expect(server.to("/api/plugins/ops/config")[1]?.body).toEqual({ targetRoomId: 9 });
    expect(server.to("/api/plugins/ops/preview/42")).toHaveLength(1);
    expect(server.to("/api/plugins/ops/reports").map((r) => ({ method: r.method, search: r.url.search }))).toEqual([
      { method: "GET", search: "" },
      { method: "GET", search: "?limit=20&messageId=42" },
      { method: "POST", search: "" },
    ]);
    expect(server.to("/api/plugins/ops/reports")[2]?.body).toEqual({
      messageId: 42,
      note: "Timeout",
      includeContext: true,
      previewDigest: "cd".repeat(32),
    });
    expect(server.to("/api/plugins/ops/reports/11")[0]).toMatchObject({
      method: "PATCH",
      body: { status: "investigating", pickedUpBy: "ops" },
    });
  });
});
