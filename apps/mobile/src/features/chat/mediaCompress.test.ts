import { describe, expect, it, vi } from "vitest";
import { compressPhotoForUpload, PHOTO_COMPRESS_MIN_BYTES, PHOTO_MAX_DIMENSION, PHOTO_QUALITY, shouldCompressPhoto } from "./mediaCompress";

describe("mediaCompress", () => {
  it("selects only large non-animated raster images when original is not requested", () => {
    expect(shouldCompressPhoto({ uri: "file:///a/photo.heic", mimeType: "image/heic", sizeBytes: 1_500_000 })).toBe(true);
    expect(shouldCompressPhoto({ uri: "file:///a/photo.jpg", kind: "image", sizeBytes: PHOTO_COMPRESS_MIN_BYTES + 1 })).toBe(true);
    expect(shouldCompressPhoto({ uri: "file:///a/small.jpg", mimeType: "image/jpeg", sizeBytes: PHOTO_COMPRESS_MIN_BYTES })).toBe(false);
    expect(shouldCompressPhoto({ uri: "file:///a/anim.gif", mimeType: "image/gif", sizeBytes: 2_000_000 })).toBe(false);
    expect(shouldCompressPhoto({ uri: "file:///a/anim.GIF", kind: "image", sizeBytes: 2_000_000 })).toBe(false);
    expect(shouldCompressPhoto({ uri: "file:///a/vector.svg", mimeType: "image/svg+xml", sizeBytes: 500_000 })).toBe(false);
    expect(shouldCompressPhoto({ uri: "file:///a/doc.pdf", mimeType: "application/pdf", kind: "file", sizeBytes: 2_000_000 })).toBe(false);
    expect(shouldCompressPhoto({ uri: "file:///a/clip.mp4", mimeType: "video/mp4", kind: "video", sizeBytes: 2_000_000 })).toBe(false);
    expect(shouldCompressPhoto({ uri: "file:///a/raw.png", mimeType: "image/png", sizeBytes: 2_000_000, original: true })).toBe(false);
  });

  it("compresses large photos with manual 1920px / 0.82 options and rewrites extension to match output", async () => {
    const compressImage = vi.fn(async () => "file:///cache/compressed-1.jpg");
    const result = await compressPhotoForUpload(
      { uri: "file:///dcim/IMG_1024.HEIC", name: "IMG_1024.HEIC", mimeType: "image/heic", kind: "image", sizeBytes: 4_000_000 },
      { compressImage, sizeOf: () => 450_000 },
    );

    expect(compressImage).toHaveBeenCalledWith("file:///dcim/IMG_1024.HEIC", {
      compressionMethod: "manual",
      maxWidth: PHOTO_MAX_DIMENSION,
      maxHeight: PHOTO_MAX_DIMENSION,
      quality: PHOTO_QUALITY,
      output: "jpg",
    });
    expect(result).toEqual({
      uri: "file:///cache/compressed-1.jpg",
      name: "IMG_1024.jpg",
      compressed: true,
    });
  });

  it("fails open to the original file on error, null output, non-smaller output, or non-RN environment", async () => {
    const input = { uri: "file:///dcim/IMG_2048.png", name: "IMG_2048.png", mimeType: "image/png", sizeBytes: 1_200_000 };

    const thrown = await compressPhotoForUpload(input, {
      compressImage: async () => {
        throw new Error("native unavailable");
      },
    });
    expect(thrown).toEqual({ uri: input.uri, name: input.name, compressed: false });

    const empty = await compressPhotoForUpload(input, { compressImage: async () => null });
    expect(empty).toEqual({ uri: input.uri, name: input.name, compressed: false });

    const bigger = await compressPhotoForUpload(input, {
      compressImage: async () => "file:///cache/out.jpg",
      sizeOf: () => 1_300_000,
    });
    expect(bigger).toEqual({ uri: input.uri, name: input.name, compressed: false });

    // Without an injected compressor in Node Vitest, dynamic import fails open cleanly.
    const nodeFallback = await compressPhotoForUpload(input);
    expect(nodeFallback).toEqual({ uri: input.uri, name: input.name, compressed: false });
  });
});
