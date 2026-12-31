import * as Device from "expo-device";
import { CameraView } from "expo-camera";
import * as DocumentPicker from "expo-document-picker";
import { File } from "expo-file-system";
import * as ImagePicker from "expo-image-picker";
import { useCallback, useReducer, useRef, useState } from "react";
import { createVideoThumbnail, Image, Video } from "react-native-compressor";
import { isServerPath } from "@/api";
import { inBackground } from "@/log";
import { activeServerId, api, mediaCache } from "@/services";
import { compressPhotoForUpload, shouldCompressPhoto } from "./mediaCompress";
import {
  capture,
  pickFailure,
  readyFiles,
  scan,
  sendUpload,
  shouldCompress,
  uploadKind,
  uploadName,
  uploadRefusal,
  uploadsReducer,
  type Captured,
  type Picked,
  type Upload,
} from "./uploads";

/** Why the file on the device can't go up, or null when it can: too big, or not readable. */
export function refusalOf(uri: string): string | null {
  const size = sizeOf(uri);
  return size === null ? "Can't read this file" : uploadRefusal(size);
}

const sizeOf = (uri: string): number | null => {
  try {
    return new File(uri).size;
  } catch {
    return null;
  }
};

/** Why the last pick or shot failed, above the box; Settings when that's where it's fixed (the camera not allowed). */
export interface UploadError {
  text: string;
  settings?: boolean;
}

/**
 * The system document scanner is there (VisionKit, or ML Kit with Google Play services), on a device with a camera: the
 * Simulator has VisionKit but nothing to scan with.
 */
const canScan = CameraView.isDocumentScannerAvailable && Device.isDevice;

/**
 * What you attach to the message: each file goes up as soon as it's picked or taken, so Send only waits for the last
 * one. A big video is made smaller on the phone first; both steps show how far they've come.
 */
export function useUploads() {
  const [uploads, dispatch] = useReducer(uploadsReducer, []);
  const [error, setError] = useState<UploadError | null>(null);
  const next = useRef(0);
  // Removed before they went up: a compression that finishes after it sends nothing.
  const removed = useRef(new Set<string>());

  const send = useCallback((u: Upload, size: number | null) => {
    if (u.kind === "video")
      createVideoThumbnail(u.uri)
        .then((frame) => dispatch({ type: "thumb", id: u.id, thumb: frame.path }))
        .catch(() => undefined); // no frame: the strip shows the video's icon
    return sendUpload(
      u,
      size,
      {
        compress: (uri, onProgress) => Video.compress(uri, { compressionMethod: "auto", progressDivider: 1 }, onProgress),
        compressPhoto: (item, itemSize) =>
          compressPhotoForUpload(
            {
              uri: item.uri,
              name: item.name,
              mimeType: item.mimeType,
              kind: item.kind,
              sizeBytes: itemSize,
              original: item.original,
            },
            {
              compressImage: (uri, options) => Image.compress(uri, options),
              sizeOf,
            },
          ),
        sizeOf,
        // The file itself is the body, sent from disk as it's read, never whole in memory.
        upload: (uri, name, onProgress) => api.files.upload(uri, name, onProgress),
        removed: (id) => removed.current.has(id),
        onUploaded: async ({ localUri, file, mimeType }) => {
          try {
            const sid = activeServerId();
            if (!sid || !isServerPath(file.url)) return;
            await mediaCache.putFromLocalFile(sid, file.url, localUri, {
              contentType: mimeType,
              width: file.width ?? null,
              height: file.height ?? null,
            });
          } catch {
            // Cache seeding is best-effort and must never fail a send.
          }
        },
      },
      dispatch,
    );
  }, []);

  const add = useCallback(
    (picked: Picked[]) => {
      const now = Date.now();
      const added = picked.map((p) => {
        const kind = uploadKind(p);
        const name = uploadName(p, now);
        const size = sizeOf(p.uri);
        const willCompress =
          (size !== null && shouldCompress(kind, size)) ||
          shouldCompressPhoto({
            uri: p.uri,
            name,
            mimeType: p.mimeType,
            kind,
            sizeBytes: size,
            original: p.original,
          });
        const upload: Upload = {
          id: `u${++next.current}`,
          name,
          kind,
          uri: p.uri,
          mimeType: p.mimeType,
          original: p.original,
          status: willCompress ? "compressing" : "sending",
          progress: 0,
        };
        return { upload, size };
      });
      dispatch({ type: "add", uploads: added.map((a) => a.upload) });
      for (const { upload, size } of added) inBackground(send(upload, size), "useUploads: send");
    },
    [send],
  );

  // A picker or camera that fails says so above the box, with Settings when that's the fix; it never rejects.
  const take = useCallback(
    async (run: () => Promise<Captured>) => {
      setError(null);
      const result = await run();
      if ("picked" in result) add(result.picked);
      else if ("failure" in result) setError({ text: result.failure, settings: result.settings });
    },
    [add],
  );

  const pickMedia = useCallback(async () => {
    setError(null);
    try {
      const result = await ImagePicker.launchImageLibraryAsync({
        mediaTypes: ["images", "videos"],
        allowsMultipleSelection: true,
        quality: 1,
      });
      if (!result.canceled) add(result.assets.map((a) => ({ uri: a.uri, name: a.fileName, mimeType: a.mimeType })));
    } catch (cause) {
      setError({ text: pickFailure("photos", cause) });
    }
  }, [add]);

  const pickFile = useCallback(async () => {
    setError(null);
    try {
      const result = await DocumentPicker.getDocumentAsync({ multiple: true, copyToCacheDirectory: true });
      if (!result.canceled) add(result.assets.map((a) => ({ uri: a.uri, name: a.name, mimeType: a.mimeType })));
    } catch (cause) {
      setError({ text: pickFailure("files", cause) });
    }
  }, [add]);

  // The system camera (Device.isDevice: the Simulator has none, and its camera picker would crash the app).
  const fromCamera = useCallback(
    (mediaTypes: ImagePicker.MediaType[]) =>
      take(() =>
        capture({
          hasCamera: Device.isDevice,
          permission: ImagePicker.requestCameraPermissionsAsync,
          launch: () => ImagePicker.launchCameraAsync({ mediaTypes, quality: 0.8 }),
        }),
      ),
    [take],
  );
  const takePhoto = useCallback(() => fromCamera(["images"]), [fromCamera]);
  const recordVideo = useCallback(() => fromCamera(["videos"]), [fromCamera]);
  const scanDocument = useCallback(
    () =>
      take(() =>
        scan(
          {
            hasScanner: canScan,
            permission: ImagePicker.requestCameraPermissionsAsync,
            scan: () => CameraView.scanDocumentAsync({ requestPdf: true, quality: 0.8 }),
          },
          Date.now(),
        ),
      ),
    [take],
  );

  const addFromUris = useCallback(
    (uris: readonly string[]) => {
      if (uris.length === 0) return;
      add(
        uris.map((uri) => {
          const name = uri.split("/").pop()?.split("?")[0] ?? null;
          return { uri, name, mimeType: "image/jpeg" };
        }),
      );
    },
    [add],
  );

  return {
    uploads,
    ...readyFiles(uploads),
    pickMedia,
    pickFile,
    addFromUris,
    takePhoto,
    recordVideo,
    scanDocument,
    canScan,
    /** Why the last pick or shot failed, or null. */
    error,
    clearError: useCallback(() => setError(null), []),
    remove: useCallback((id: string) => {
      removed.current.add(id);
      dispatch({ type: "remove", id });
    }, []),
  };
}
