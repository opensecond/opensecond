import { useCallback, useEffect, useRef, useState } from "react";
import type { ChatFile } from "@/api/types.ts";
import { isHeicFile } from "@/features/fileViewer/heicClient.ts";
import {
  createLocalImagePreviewUrl,
  resolveAttachmentMimeType,
  revokePreviewUrl,
  type ComposerAttachment,
} from "@/state/workspaceStore.ts";

/**
 * Where a composer's words go when they are not a room's own message: a task's thread or a run on a device. The page
 * owns the draft, the files and the send; the shared Composer card draws them exactly as it draws a room's.
 */
export interface ComposerTarget {
  /** The text box's accessible name. */
  label: string;
  draft: string;
  onDraftChange: (text: string) => void;
  attachments: readonly ComposerAttachment[];
  onAttach: (data: Blob | Uint8Array, name: string, kind: ComposerAttachment["kind"], mimeType?: string) => Promise<void>;
  onRemoveAttachment: (id: string) => void;
  sending: boolean;
  onSend: () => void;
  /** Stops the work in flight: the ink-circle Stop while it runs. */
  onStop?: () => void;
  /** A quiet line above the text saying where the next words go (a run picked with its Reply). */
  hint?: string | null;
  /** A quiet dotted note above the text, such as "Your message waits until this step ends". */
  note?: string | null;
  /** Follow-ups already waiting behind the current turn. */
  queued?: number;
}

export type UploadComposerFile = (data: Blob, name: string, mimeType: string) => Promise<ChatFile>;

/**
 * A page's own composer files: each one shows at once (images as thumbnails) and uploads in the background, the way a
 * room's attachments do. `files` lists the uploaded ones, ready to send.
 */
export function useComposerFiles(upload: UploadComposerFile | null, onUploadFailed?: (name: string) => void) {
  const [attachments, setAttachments] = useState<ComposerAttachment[]>([]);
  // Previews are object URLs: give back the ones still held when the page goes.
  const previewsRef = useRef(new Set<string>());
  useEffect(() => {
    const previews = previewsRef.current;
    return () => {
      for (const url of previews) revokePreviewUrl(url);
      previews.clear();
    };
  }, []);
  const release = (url?: string | null) => {
    if (!url) return;
    revokePreviewUrl(url);
    previewsRef.current.delete(url);
  };

  const attach = useCallback(
    async (data: Blob | Uint8Array, name: string, kind: ComposerAttachment["kind"], contentType?: string) => {
      const id = `att-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
      const mimeType = resolveAttachmentMimeType(data, name, contentType);
      const previewUrl = kind === "image" && !isHeicFile(name, mimeType) ? createLocalImagePreviewUrl(data, mimeType) : null;
      if (previewUrl) previewsRef.current.add(previewUrl);
      setAttachments((prev) => [...prev, { id, name, kind, mimeType, previewUrl, uploading: true, progress: 0.25 }]);
      const settle = (patch: Partial<ComposerAttachment>) =>
        setAttachments((prev) => prev.map((a) => (a.id === id ? { ...a, uploading: false, ...patch } : a)));
      try {
        const blob = data instanceof Blob ? data : new Blob([new Uint8Array(data)], mimeType ? { type: mimeType } : undefined);
        const uploaded = upload ? await upload(blob, name, mimeType ?? "application/octet-stream") : { name, kind, url: "", path: name };
        settle({ progress: 1, uploaded });
      } catch (err) {
        settle({ error: err instanceof Error ? err.message : "Upload failed" });
        onUploadFailed?.(name);
      }
    },
    [onUploadFailed, upload],
  );

  const remove = (id: string) => {
    release(attachments.find((a) => a.id === id)?.previewUrl);
    setAttachments((prev) => prev.filter((a) => a.id !== id));
  };

  const clear = () => {
    for (const att of attachments) release(att.previewUrl);
    setAttachments([]);
  };

  const files = attachments.flatMap((a) => (a.uploaded ? [a.uploaded] : []));
  return { attachments, attach, remove, clear, files };
}
