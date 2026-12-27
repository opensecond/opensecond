import { describe, expect, it } from "vitest";
import type { CheckDuplicateResponse, EnsureIssuesChannelResponse, TrackIssueReply } from "@/api";
import { fakeApi, json } from "@/test/fakes";

describe("issues endpoints", () => {
  it("delegates ensureChannel, checkDuplicate, track, and resolveDuplicate", async () => {
    const { server, api } = fakeApi();
    const channel: EnsureIssuesChannelResponse = { created: true, name: "issues", room: 21, spaceId: 2 };
    const dupes: CheckDuplicateResponse = { duplicates: [] };
    const tracked: TrackIssueReply = { ok: true, key: "T-12", room: 21, task: 12 };

    server.on("POST", "/api/issues/channel", () => json(200, channel));
    server.on("POST", "/api/issues/check-duplicate", () => json(200, dupes));
    server.on("POST", "/api/issues/track", () => json(200, tracked));
    server.on("POST", "/api/issues/resolve-duplicate", () => json(200, tracked));

    expect(await api.issues.ensureChannel()).toEqual(channel);
    expect(await api.issues.ensureChannel({ spaceId: 2 })).toEqual(channel);
    expect(await api.issues.checkDuplicate({ text: "Login fails", spaceId: 2 })).toEqual(dupes);
    expect(await api.issues.track({ messageId: 88, text: "Login fails", spaceId: 2, forceNew: false })).toEqual(tracked);
    expect(await api.issues.resolveDuplicate({ messageId: 88, action: "merge" })).toEqual(tracked);

    expect(server.to("/api/issues/channel").map((r) => r.body)).toEqual([{}, { spaceId: 2 }]);
    expect(server.to("/api/issues/check-duplicate")[0]?.body).toEqual({ text: "Login fails", spaceId: 2 });
    expect(server.to("/api/issues/track")[0]?.body).toEqual({ messageId: 88, text: "Login fails", spaceId: 2, forceNew: false });
    expect(server.to("/api/issues/resolve-duplicate")[0]?.body).toEqual({ messageId: 88, action: "merge" });
  });
});
