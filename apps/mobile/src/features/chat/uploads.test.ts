import { describe, expect, it, vi } from "vitest";
import type { ChatFile } from "@/api";
import { createMirrorDb } from "@/mirror";
import { createNodeSqliteAdapter } from "@/mirror/nodeSqliteAdapter";
import { createMediaCache, type MediaFileSystem } from "@/features/files/mediaCache";
import { CHAT_THUMB_WIDTH_SINGLE, createServerImageLoader, withThumbWidth } from "@/features/files/serverImageLoader";
import {
  capture,
  compressAboveBytes,
  maxUploadBytes,
  pickFailure,
  readyFiles,
  scan,
  sendUpload,
  shouldCompress,
  type SendDeps,
  uploadFailure,
  uploadKind,
  uploadName,
  uploadRefusal,
  uploadsReducer,
  type Upload,
  type UploadAction,
} from "./uploads";

const now = Date.parse("2026-11-24T10:00:00Z");

describe("uploadName", () => {
  it("keeps the picker's name, without slashes", () => {
    expect(uploadName({ uri: "file:///c/1.jpg", name: "IMG 0001.jpg" }, now)).toBe("IMG 0001.jpg");
    expect(uploadName({ uri: "file:///c/x", name: "a/b.pdf" }, now)).toBe("a-b.pdf");
  });

  it("makes one up from the type, else the address", () => {
    expect(uploadName({ uri: "file:///c/x", mimeType: "image/jpeg" }, now)).toBe("photo-1795514400.jpg");
    expect(uploadName({ uri: "file:///c/clip.MOV?x=1", mimeType: "video/unknown" }, now)).toBe("video-1795514400.mov");
    expect(uploadName({ uri: "content://media/42" }, now)).toBe("file-1795514400.bin");
  });
});

describe("failures", () => {
  it("keeps the server's reason for a failed upload", () => {
    expect(uploadFailure(new Error("Too large for this server"))).toBe("Too large for this server");
    expect(uploadFailure(new Error(""))).toBeUndefined();
    expect(uploadFailure("gone")).toBeUndefined();
  });

  it("says which picker failed, and why when it's known", () => {
    expect(pickFailure("photos", new Error("No access to the library"))).toBe("Couldn't open the photos: No access to the library");
    expect(pickFailure("files", undefined)).toBe("Couldn't open the files.");
  });
});

describe("uploadKind", () => {
  it("goes by the type, then the name", () => {
    expect(uploadKind({ uri: "x", mimeType: "image/png" })).toBe("image");
    expect(uploadKind({ uri: "x", mimeType: "video/mp4" })).toBe("video");
    expect(uploadKind({ uri: "x", name: "clip.mp4" })).toBe("video");
    expect(uploadKind({ uri: "x", name: "report.html", mimeType: "text/html" })).toBe("file");
  });
});

describe("uploads", () => {
  const up = (id: string): Upload => ({ id, name: `${id}.png`, kind: "image", uri: `file:///${id}`, status: "sending" });
  const file = (id: string) => ({ name: `${id}.png`, url: `/uploads/${id}.png`, kind: "image" as const, path: `/srv/${id}.png` });

  it("goes with the message once every file is up, the failed ones left out", () => {
    let s = uploadsReducer([], { type: "add", uploads: [up("a"), up("b"), up("c")] });
    s = uploadsReducer(s, { type: "sent", id: "a", file: file("a") });
    expect(readyFiles(s)).toEqual({ files: [file("a")], sending: true });
    s = uploadsReducer(s, { type: "failed", id: "b", error: "Over 500 MB: too big to send" });
    expect(s.find((u) => u.id === "b")?.error).toBe("Over 500 MB: too big to send");
    s = uploadsReducer(s, { type: "remove", id: "c" });
    expect(readyFiles(s)).toEqual({ files: [file("a")], sending: false });
    expect(uploadsReducer(s, { type: "clear" })).toEqual([]);
  });
});

describe("uploadRefusal", () => {
  it("refuses a file over 500 MB before it goes up", () => {
    expect(uploadRefusal(maxUploadBytes)).toBeNull();
    expect(uploadRefusal(maxUploadBytes + 1)).toBe("Over 500 MB: too big to send");
  });
});

describe("the camera", () => {
  const allowed = async () => ({ granted: true, canAskAgain: true });
  const shot = { canceled: false, assets: [{ uri: "file:///c/shot.jpg", fileName: null, mimeType: "image/jpeg" }] };

  it("takes what the camera gives once it's allowed, as a picked file", async () => {
    expect(await capture({ hasCamera: true, permission: allowed, launch: async () => shot })).toEqual({
      picked: [{ uri: "file:///c/shot.jpg", name: null, mimeType: "image/jpeg" }],
    });
  });

  it("gives nothing when the shot is cancelled", async () => {
    expect(await capture({ hasCamera: true, permission: allowed, launch: async () => ({ canceled: true, assets: null }) })).toEqual({
      canceled: true,
    });
  });

  it("says the camera isn't allowed, and offers Settings, without opening it", async () => {
    const launch = vi.fn();
    const denied = await capture({ hasCamera: true, permission: async () => ({ granted: false, canAskAgain: false }), launch });
    expect(denied).toEqual({ failure: "OpenSecond isn't allowed to use the camera. You can allow it in Settings.", settings: true });
    expect(launch).not.toHaveBeenCalled();
  });

  it("says there's no camera, without asking for it or opening it", async () => {
    const permission = vi.fn();
    const launch = vi.fn();
    expect(await capture({ hasCamera: false, permission, launch })).toEqual({ failure: "This device has no camera." });
    expect(permission).not.toHaveBeenCalled();
    expect(launch).not.toHaveBeenCalled();
  });

  it("says why the camera failed", async () => {
    const failing = async () => Promise.reject(new Error("Camera busy"));
    expect(await capture({ hasCamera: true, permission: allowed, launch: failing })).toEqual({
      failure: "Couldn't open the camera: Camera busy",
    });
  });
});

describe("the document scanner", () => {
  const allowed = async () => ({ granted: true, canAskAgain: true });

  it("sends the scan as one PDF when there is one, else its pages as pictures", async () => {
    const withPdf = async () => ({ pages: ["file:///c/1.jpg", "file:///c/2.jpg"], pdfUri: "file:///c/scan.pdf" });
    expect(await scan({ hasScanner: true, permission: allowed, scan: withPdf }, now)).toEqual({
      picked: [{ uri: "file:///c/scan.pdf", name: "scan-1795514400.pdf", mimeType: "application/pdf" }],
    });
    const pagesOnly = async () => ({ pages: ["file:///c/1.jpg"] });
    expect(await scan({ hasScanner: true, permission: allowed, scan: pagesOnly }, now)).toEqual({
      picked: [{ uri: "file:///c/1.jpg", name: null, mimeType: "image/jpeg" }],
    });
  });

  it("gives nothing when the scan is cancelled, and says so where there's no scanner or no camera access", async () => {
    expect(await scan({ hasScanner: true, permission: allowed, scan: async () => null }, now)).toEqual({ canceled: true });
    expect(await scan({ hasScanner: false, permission: allowed, scan: vi.fn() }, now)).toEqual({
      failure: "This device can't scan documents.",
    });
    expect(await scan({ hasScanner: true, permission: async () => ({ granted: false, canAskAgain: false }), scan: vi.fn() }, now)).toEqual({
      failure: "OpenSecond isn't allowed to use the camera. You can allow it in Settings.",
      settings: true,
    });
  });
});

describe("big videos", () => {
  it("are made smaller before they go up; pictures, files and short videos go as they are", () => {
    expect(shouldCompress("video", compressAboveBytes + 1)).toBe(true);
    expect(shouldCompress("video", compressAboveBytes)).toBe(false);
    expect(shouldCompress("image", maxUploadBytes)).toBe(false);
    expect(shouldCompress("file", maxUploadBytes)).toBe(false);
  });

  it("show how far making them smaller, then sending them, has come", () => {
    const clip: Upload = { id: "v", name: "video.mov", kind: "video", uri: "file:///c/big.mov", status: "compressing", progress: 0 };
    let s = uploadsReducer([], { type: "add", uploads: [clip] });
    expect(readyFiles(s).sending).toBe(true);
    s = uploadsReducer(s, { type: "progress", id: "v", progress: 0.4 });
    expect(s[0]).toMatchObject({ status: "compressing", progress: 0.4 });
    s = uploadsReducer(s, { type: "compressed", id: "v", uri: "file:///c/small.mp4", name: "video.mp4" });
    expect(s[0]).toMatchObject({ status: "sending", progress: 0, uri: "file:///c/small.mp4" });
    s = uploadsReducer(s, { type: "thumb", id: "v", thumb: "file:///c/frame.jpg" });
    s = uploadsReducer(s, { type: "progress", id: "v", progress: 0.5 });
    expect(s[0]).toMatchObject({ status: "sending", progress: 0.5, thumb: "file:///c/frame.jpg" });
    // An upload removed meanwhile stays removed.
    expect(uploadsReducer([], { type: "progress", id: "v", progress: 0.9 })).toEqual([]);
  });
});

describe("sending an upload", () => {
  const clip: Upload = { id: "v", name: "IMG_1.MOV", kind: "video", uri: "file:///c/IMG_1.MOV", status: "compressing", progress: 0 };
  const stored = { name: "IMG_1.mp4", url: "/uploads/IMG_1.mp4", kind: "video" as const, path: "/srv/IMG_1.mp4" };

  // Runs one upload through the strip's reducer, as the hook does, and keeps every step's state.
  async function run(u: Upload, size: number | null, deps: Partial<SendDeps>) {
    let state = uploadsReducer([], { type: "add", uploads: [u] });
    const states: Upload[][] = [];
    const dispatch = (action: UploadAction) => states.push((state = uploadsReducer(state, action)));
    const upload = vi.fn(async (_uri: string, _name: string, onProgress: (f: number) => void) => {
      onProgress(0.5);
      onProgress(1);
      return stored;
    });
    await sendUpload(
      u,
      size,
      {
        compress: async (_uri, onProgress) => {
          onProgress(0.3);
          onProgress(0.301); // the same whole percent: shown once
          return "file:///c/small.mp4";
        },
        sizeOf: () => 2_000_000,
        upload,
        removed: () => false,
        ...deps,
      },
      dispatch,
    );
    return { state, states, upload: deps.upload ?? upload };
  }

  it("makes a big video smaller, then sends the smaller copy under an MP4 name, showing how far each step has come", async () => {
    const { state, states, upload } = await run(clip, 300_000_000, {});
    expect(states.map((s) => [s[0]?.status, s[0]?.progress])).toEqual([
      ["compressing", 0.3],
      ["sending", 0],
      ["sending", 0.5],
      ["sending", 1],
      ["sent", 1],
    ]);
    expect(upload).toHaveBeenCalledWith("file:///c/small.mp4", "IMG_1.mp4", expect.any(Function));
    expect(readyFiles(state)).toEqual({ files: [stored], sending: false });
  });

  it("sends the original when it can't be made smaller", async () => {
    const { upload } = await run(clip, 300_000_000, {
      compress: async () => Promise.reject(new Error("no codec")),
      sizeOf: () => 300_000_000,
    });
    expect(upload).toHaveBeenCalledWith("file:///c/IMG_1.MOV", "IMG_1.MOV", expect.any(Function));
  });

  it("sends nothing for a video removed while it was being made smaller", async () => {
    const upload = vi.fn();
    const { states } = await run(clip, 300_000_000, { removed: () => true, upload });
    expect(upload).not.toHaveBeenCalled();
    expect(states.at(-1)?.[0]?.status).toBe("compressing");
  });

  it("refuses a video still over 500 MB once made smaller, and a file it can't read", async () => {
    const upload = vi.fn();
    const big = await run(clip, 900_000_000, { sizeOf: () => maxUploadBytes + 1, upload });
    expect(big.state[0]).toMatchObject({ status: "failed", error: "Over 500 MB: too big to send" });
    const unreadable = await run({ ...clip, status: "sending" }, null, { upload });
    expect(unreadable.state[0]).toMatchObject({ status: "failed", error: "Can't read this file" });
    expect(upload).not.toHaveBeenCalled();
  });

  it("sends a picture as it is, and says why an upload failed", async () => {
    const photo: Upload = { id: "p", name: "a.png", kind: "image", uri: "file:///c/a.png", status: "sending" };
    const compress = vi.fn();
    const sent = await run(photo, 1000, { compress });
    expect(compress).not.toHaveBeenCalled();
    expect(sent.upload).toHaveBeenCalledWith("file:///c/a.png", "a.png", expect.any(Function));
    const failed = await run(photo, 1000, { upload: async () => Promise.reject(new Error("Signed out")) });
    expect(failed.state[0]).toMatchObject({ status: "failed", error: "Signed out" });
  });

  it("compresses a large photo before upload, fails open on error, and skips upload when removed during compression", async () => {
    const bigPhoto: Upload = {
      id: "p2",
      name: "IMG_9.HEIC",
      kind: "image",
      uri: "file:///c/IMG_9.HEIC",
      mimeType: "image/heic",
      status: "compressing",
      progress: 0,
    };
    const compressPhoto = vi.fn(async () => ({ uri: "file:///cache/IMG_9.jpg", name: "IMG_9.jpg", compressed: true }));
    const sent = await run(bigPhoto, 4_000_000, { compressPhoto, sizeOf: () => 350_000 });
    expect(compressPhoto).toHaveBeenCalledTimes(1);
    expect(sent.upload).toHaveBeenCalledWith("file:///cache/IMG_9.jpg", "IMG_9.jpg", expect.any(Function));
    expect(sent.states.map((s) => s[0]?.status)).toEqual(["sending", "sending", "sending", "sent"]);

    const failOpen = await run(bigPhoto, 4_000_000, {
      compressPhoto: async () => Promise.reject(new Error("compress failed")),
      sizeOf: () => 4_000_000,
    });
    expect(failOpen.upload).toHaveBeenCalledWith("file:///c/IMG_9.HEIC", "IMG_9.HEIC", expect.any(Function));

    const upload = vi.fn();
    await run(bigPhoto, 4_000_000, { compressPhoto, removed: () => true, upload });
    expect(upload).not.toHaveBeenCalled();
  });

  it("seeds mediaCache via onUploaded (clearing stale MIME after compression) and never fails sends if seeding throws or rejects", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const files = new Map<string, Uint8Array>([
      ["file:///c/sent.jpg", new Uint8Array([1, 2, 3, 4])],
      ["file:///cache/IMG_9.jpg", new Uint8Array([5, 6, 7, 8])],
    ]);
    const fs: MediaFileSystem = {
      mediaDirFor: (hash) => `file:///docs/media/${hash}`,
      resolveUri: (stored) => (stored.startsWith("file://") ? stored : `file:///docs/${stored}`),
      existsSync: (p) => (files.get(p)?.byteLength ?? 0) > 0,
      exists: (p) => Promise.resolve((files.get(p)?.byteLength ?? 0) > 0),
      writeFile: async (dir, name, bytes) => {
        const uri = `${dir}/${name}`;
        files.set(uri, bytes);
        return uri;
      },
      copyFromUri: async (src, dir, name) => {
        const bytes = files.get(src);
        if (!bytes) throw new Error("missing");
        const uri = `${dir}/${name}`;
        files.set(uri, bytes.slice());
        return { uri, byteSize: bytes.byteLength };
      },
      deleteFile: async (p) => {
        files.delete(p);
      },
      deleteDir: async () => undefined,
    };
    const cache = createMediaCache({ mirror, fs });
    const fetchResponse = vi.fn();
    const loader = createServerImageLoader({
      fetchResponse,
      diskCache: cache.asDiskCache(() => "machine:seed"),
    });

    const photo: Upload = {
      id: "u-seed",
      name: "sent.jpg",
      kind: "image",
      uri: "file:///c/sent.jpg",
      mimeType: "image/jpeg",
      status: "sending",
    };
    const serverPhoto = { name: "sent.jpg", url: "/uploads/sent.jpg", kind: "image" as const, path: "/srv/sent.jpg" };
    let seedDone: Promise<void> = Promise.resolve();
    const onUploaded = vi.fn((uploaded: { localUri: string; name: string; file: ChatFile; mimeType?: string | null }) => {
      seedDone = cache
        .putFromLocalFile("machine:seed", uploaded.file.url, uploaded.localUri, { contentType: uploaded.mimeType })
        .then(() => undefined);
      return seedDone;
    });
    const res = await run(photo, 4, {
      upload: async () => serverPhoto,
      onUploaded,
    });
    expect(res.state[0]?.status).toBe("sent");
    await seedDone;
    expect(onUploaded).toHaveBeenCalledWith({
      localUri: "file:///c/sent.jpg",
      name: "sent.jpg",
      file: serverPhoto,
      mimeType: "image/jpeg",
    });
    // Thumb request is satisfied immediately by the seeded original with zero network fetches.
    const thumbReq = withThumbWidth("/uploads/sent.jpg", CHAT_THUMB_WIDTH_SINGLE, "webp");
    expect(loader.getCachedUri(thumbReq, "/uploads/sent.jpg")).toMatch(/^file:\/\/\/docs\/media\/.+\.jpg$/);
    expect(fetchResponse).not.toHaveBeenCalled();

    // Compressed upload clears stale pre-compression mimeType so mediaCache stores the new format.
    const compressedPhoto: Upload = {
      id: "u-comp",
      name: "IMG_9.HEIC",
      kind: "image",
      uri: "file:///c/IMG_9.HEIC",
      mimeType: "image/heic",
      status: "compressing",
      progress: 0,
    };
    const onCompressedUploaded = vi.fn();
    await run(compressedPhoto, 4_000_000, {
      compressPhoto: async () => ({ uri: "file:///cache/IMG_9.jpg", name: "IMG_9.jpg", compressed: true }),
      sizeOf: () => 350_000,
      upload: async () => ({ name: "IMG_9.jpg", url: "/uploads/IMG_9.jpg", kind: "image" as const, path: "/srv/IMG_9.jpg" }),
      onUploaded: onCompressedUploaded,
    });
    await Promise.resolve();
    expect(onCompressedUploaded).toHaveBeenCalledWith(expect.objectContaining({ localUri: "file:///cache/IMG_9.jpg", mimeType: null }));

    // Sync throw or async rejection inside onUploaded never fails the upload.
    const syncThrow = await run(photo, 4, {
      upload: async () => serverPhoto,
      onUploaded: () => {
        throw new Error("disk full");
      },
    });
    expect(syncThrow.state[0]?.status).toBe("sent");

    const asyncReject = await run(photo, 4, {
      upload: async () => serverPhoto,
      onUploaded: async () => Promise.reject(new Error("permission denied")),
    });
    expect(asyncReject.state[0]?.status).toBe("sent");

    adapter.closeSync();
  });
});
