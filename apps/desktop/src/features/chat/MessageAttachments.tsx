import { Suspense, lazy, useEffect, useState, type CSSProperties } from "react";
import type { ChatFile, TaskArtifact } from "@/api/types.ts";
import { cn, useToast, Icon } from "@/design-system/index.ts";
import { inferFileMimeType } from "@/features/fileViewer/fileViewerUtils.ts";
import { decodeHeicBytesToBlobUrl, isHeicFile } from "@/features/fileViewer/heicClient.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
const LazyInlineVideoPlayer = lazy(() => import("./InlineVideoPlayer.tsx").then((m) => ({ default: m.InlineVideoPlayer })));
const LazyPhotoSlicesStrip = lazy(() => import("./PhotoSlicesStrip.tsx").then((m) => ({ default: m.PhotoSlicesStrip })));
const LazyXReplyCard = lazy(() => import("./XReplyCard.tsx").then((m) => ({ default: m.XReplyCard })));

const MAX_IMAGE_WIDTH = 300;
const MAX_IMAGE_HEIGHT = 240;
const FALLBACK_IMAGE_RATIO = 4 / 3;

const pos = (n?: number | null): number | null => (typeof n === "number" && Number.isFinite(n) && n > 0 ? n : null);

function isDirectNonHeicUrl(url: string, isHeic: boolean): boolean {
  return !isHeic && (url.startsWith("data:") || url.startsWith("blob:") || (/^https?:\/\//i.test(url) && !url.includes("/uploads/")));
}

function computeFrameStyle(file: ChatFile, ratio: number | null, loading: boolean): CSSProperties | undefined {
  const effectiveRatio = ratio ?? (loading ? FALLBACK_IMAGE_RATIO : null);
  if (effectiveRatio === null) return undefined;
  const clamped = Math.min(4, Math.max(0.25, effectiveRatio));
  const naturalW = pos(file.width);
  const maxW = Math.min(MAX_IMAGE_WIDTH, Math.round(MAX_IMAGE_HEIGHT * clamped));
  return { width: `${Math.max(1, naturalW !== null ? Math.min(naturalW, maxW) : maxW)}px`, aspectRatio: String(effectiveRatio) };
}

function FileAttachmentChip({ file, mine, onClick }: { file: ChatFile; mine: boolean; onClick: () => void }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={cn(
        "inline-flex items-center gap-1.5 rounded-full border px-2 py-1 text-caption font-medium transition-opacity hover:opacity-85",
        mine ? "border-white/25 bg-black/15 text-current" : "border-[var(--eh-border)] bg-[var(--eh-surface-raised)] text-[var(--eh-text)]",
      )}
    >
      <Icon name="file-text" className="h-3.5 w-3.5 shrink-0" />
      <span className="max-w-[200px] truncate">{file.name}</span>
    </button>
  );
}

function useResolvedChatImage(file: ChatFile) {
  const store = useWorkspaceStoreApi();
  const isHeic = isHeicFile(file.name || file.url);
  const [previewUrl, setPreviewUrl] = useState<string | null>(() => (isDirectNonHeicUrl(file.url, isHeic) ? file.url : null));
  const [fallbackToChip, setFallbackToChip] = useState<boolean>(() =>
    isDirectNonHeicUrl(file.url, isHeic) ? false : !file.url || file.url.startsWith("preview://") || !store.getState().getClient(),
  );
  const rawThumbHash = file.thumbhash?.trim() ?? "";
  const w = pos(file.width);
  const h = pos(file.height);
  const knownAspectRatio = w !== null && h !== null ? w / h : null;
  const [thumbPlaceholder, setThumbPlaceholder] = useState<{
    hash: string;
    dataUri: string | null;
    aspectRatio: number | null;
  } | null>(null);

  useEffect(() => {
    if (isDirectNonHeicUrl(file.url, isHeic)) {
      setPreviewUrl(file.url);
      setFallbackToChip(false);
      return undefined;
    }

    if (file.url.startsWith("preview://")) {
      setPreviewUrl(null);
      setFallbackToChip(true);
      return undefined;
    }

    const client = store.getState().getClient();
    if (!client || !file.url) {
      setPreviewUrl(null);
      setFallbackToChip(true);
      return undefined;
    }

    setPreviewUrl(null);
    setFallbackToChip(false);
    const controller = new AbortController();
    let createdBlob: string | null = null;
    const st = store.getState();
    const serverUrl = st.primaryUrl ?? st.activeUrl ?? client.getBaseUrl?.() ?? "";
    const mediaCache = serverUrl ? getDesktopBridge().mediaCache : undefined;

    const renderBytes = async (data: ArrayBuffer | Uint8Array, cachedMime?: string) => {
      if (controller.signal.aborted) return;
      if (isHeic) {
        const decoded = await decodeHeicBytesToBlobUrl(file.url, data);
        if (controller.signal.aborted) return;
        if (decoded.ok) {
          setPreviewUrl(decoded.url);
          setFallbackToChip(false);
        } else {
          setFallbackToChip(true);
        }
        return;
      }
      const mime = cachedMime || inferFileMimeType(file.name || file.url);
      const blobPart = data instanceof Uint8Array ? new Uint8Array(data) : data;
      createdBlob = URL.createObjectURL(new Blob([blobPart], { type: mime }));
      setPreviewUrl(createdBlob);
      setFallbackToChip(false);
    };

    const fetchAndRender = () => {
      client
        .fetchBytes(file.url, controller.signal)
        .then(async (buf) => {
          if (controller.signal.aborted) return;
          const mime = inferFileMimeType(file.name || file.url);
          if (mediaCache && serverUrl) {
            mediaCache.put(serverUrl, file.url, new Uint8Array(buf), mime).catch(() => undefined);
          }
          await renderBytes(buf, mime);
        })
        .catch(() => {
          if (!controller.signal.aborted) setFallbackToChip(true);
        });
    };

    if (mediaCache && serverUrl) {
      mediaCache
        .get(serverUrl, file.url)
        .then((hit) => {
          if (controller.signal.aborted) return;
          if (hit && hit.bytes.byteLength > 0) {
            renderBytes(hit.bytes, hit.mimeType).catch(() => {
              if (!controller.signal.aborted) setFallbackToChip(true);
            });
            return;
          }
          fetchAndRender();
        })
        .catch(() => {
          if (!controller.signal.aborted) fetchAndRender();
        });
    } else {
      fetchAndRender();
    }

    return () => {
      controller.abort();
      if (createdBlob) URL.revokeObjectURL(createdBlob);
    };
  }, [file.name, file.url, isHeic, store]);

  useEffect(() => {
    if (!rawThumbHash || previewUrl || fallbackToChip) return undefined;
    let cancelled = false;
    import("@opensecond/content-core/thumbHash")
      .then((mod) => {
        if (cancelled) return;
        const dataUri = mod.thumbHashToDataUri(rawThumbHash);
        const aspectRatio = knownAspectRatio ?? mod.resolveImageAspectRatio({ thumbhash: rawThumbHash });
        setThumbPlaceholder({ hash: rawThumbHash, dataUri, aspectRatio });
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [rawThumbHash, previewUrl, fallbackToChip, knownAspectRatio]);

  return { previewUrl, fallbackToChip, setFallbackToChip, rawThumbHash, knownAspectRatio, thumbPlaceholder };
}

function renderImageNode(
  file: ChatFile,
  state: ReturnType<typeof useResolvedChatImage>,
  className: string,
  uploading: boolean,
  placeholderTestId?: string,
) {
  const thumb = state.thumbPlaceholder?.hash === state.rawThumbHash ? state.thumbPlaceholder : null;
  if (state.previewUrl) {
    return (
      <img
        src={state.previewUrl}
        alt={file.name}
        data-uploading={uploading ? "true" : "false"}
        onError={() => state.setFallbackToChip(true)}
        className={cn(className, "eh-upload-sharpen")}
      />
    );
  }
  if (thumb?.dataUri) {
    return (
      <img
        src={thumb.dataUri}
        alt=""
        aria-hidden="true"
        data-testid={placeholderTestId}
        className={cn(className, "scale-110 object-cover")}
        style={{ filter: "blur(10px)" }}
      />
    );
  }
  return <span aria-hidden="true" className="block h-full w-full animate-pulse bg-[var(--eh-surface-raised)]" />;
}

function ResolvedChatImage({ file, className, uploading = false }: { file: ChatFile; className: string; uploading?: boolean }) {
  const state = useResolvedChatImage(file);
  if (state.fallbackToChip) {
    return (
      <span className="flex h-full w-full items-center justify-center bg-[var(--eh-surface-raised)] text-caption text-[var(--eh-text-faint)]">
        {file.name}
      </span>
    );
  }
  return renderImageNode(file, state, className, uploading);
}

function ChatImageAttachment({
  file,
  mine,
  uploading = false,
  onOpenFile,
}: {
  file: ChatFile;
  mine: boolean;
  uploading?: boolean;
  onOpenFile: (file: ChatFile) => void;
}) {
  const state = useResolvedChatImage(file);
  if (state.fallbackToChip) return <FileAttachmentChip file={file} mine={mine} onClick={() => onOpenFile(file)} />;
  const thumb = state.thumbPlaceholder?.hash === state.rawThumbHash ? state.thumbPlaceholder : null;
  const frameStyle = computeFrameStyle(
    file,
    state.previewUrl ? state.knownAspectRatio : (state.knownAspectRatio ?? thumb?.aspectRatio ?? null),
    !state.previewUrl,
  );
  return (
    <button
      type="button"
      data-testid="chat-image-frame"
      aria-label={state.previewUrl ? undefined : file.name}
      style={frameStyle}
      onClick={() => onOpenFile(file)}
      className="group/img relative block max-w-[300px] overflow-hidden rounded-[10px] border border-[var(--eh-border-subtle)] bg-black/5 text-left"
    >
      {renderImageNode(
        file,
        state,
        cn("max-h-[240px] rounded-[10px] object-cover group-hover/img:scale-[1.01]", frameStyle ? "h-full w-full" : "max-w-full"),
        uploading,
        "chat-image-placeholder",
      )}
    </button>
  );
}

export interface MessageAttachmentsProps {
  files?: readonly ChatFile[] | null;
  xReplies?: readonly TaskArtifact[] | null;
  mine: boolean;
  uploading?: boolean;
  onOpenFile: (file: ChatFile) => void;
  onOpenExternal: (url: string) => void;
}

/** Renders inline video players, decoded/HEIC image thumbnails, file chips, and X Reply cards inside a message bubble. */
export function MessageAttachments({ files, xReplies, mine, uploading = false, onOpenFile, onOpenExternal }: MessageAttachmentsProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const [localPostedByArtifact, setLocalPostedByArtifact] = useState<Record<number, number>>({});

  const hasFiles = Boolean(files && files.length > 0);
  const hasXReplies = Boolean(xReplies && xReplies.length > 0);
  if (!hasFiles && !hasXReplies) return null;

  const handleMarkXPosted = async (artifactId: number, optionIndex: number) => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setLocalPostedByArtifact((prev) => ({ ...prev, [artifactId]: optionIndex }));
      return;
    }
    try {
      await client.applySettings({ xPosted: artifactId, option: optionIndex });
      setLocalPostedByArtifact((prev) => ({ ...prev, [artifactId]: optionIndex }));
      await store.getState().refreshRoomState();
    } catch (err) {
      pushToast({
        title: "Not marked posted",
        description: err instanceof Error ? err.message : "Could not mark reply as posted.",
        tone: "danger",
      });
      throw err;
    }
  };

  const videos = (files ?? []).filter((f) => f.kind === "video");
  const images = (files ?? []).filter((f) => f.kind === "image");
  const otherFiles = (files ?? []).filter((f) => f.kind !== "video" && f.kind !== "image");

  return (
    <div className="flex flex-col gap-2 pt-0.5">
      {videos.length > 0 && (
        <Suspense fallback={null}>
          {videos.map((file, idx) => (
            <LazyInlineVideoPlayer key={`vid-${file.url}-${idx}`} file={file} onExpand={onOpenFile} />
          ))}
        </Suspense>
      )}

      {images.length >= 2 && (
        <Suspense fallback={null}>
          <LazyPhotoSlicesStrip
            images={images}
            uploading={uploading}
            renderImage={(file, opts) => <ResolvedChatImage file={file} className={opts.className} uploading={opts.uploading} />}
          />
        </Suspense>
      )}

      {images.length === 1 && images[0] && (
        <div className="flex flex-wrap gap-2">
          <ChatImageAttachment file={images[0]} mine={mine} uploading={uploading} onOpenFile={onOpenFile} />
        </div>
      )}

      {otherFiles.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {otherFiles.map((file, idx) => (
            <FileAttachmentChip key={`file-${file.url}-${idx}`} file={file} mine={mine} onClick={() => onOpenFile(file)} />
          ))}
        </div>
      )}

      {hasXReplies && (
        <Suspense fallback={null}>
          <div className="flex flex-col gap-2">
            {xReplies!
              .filter((art) => Boolean(art.x))
              .map((art) => {
                const localChoice = localPostedByArtifact[art.id];
                const effectiveArtifact: TaskArtifact =
                  typeof localChoice === "number" && art.x && !art.x.posted
                    ? {
                        ...art,
                        x: {
                          ...art.x,
                          posted: {
                            option: localChoice,
                            text: (art.x.replies ?? [])[localChoice]?.text ?? "",
                            at: new Date().toISOString(),
                          },
                        },
                      }
                    : art;
                return (
                  <LazyXReplyCard
                    key={`msg-x-${art.id}`}
                    artifact={effectiveArtifact}
                    compact={false}
                    onOpenExternal={onOpenExternal}
                    onMarkPosted={handleMarkXPosted}
                  />
                );
              })}
          </div>
        </Suspense>
      )}
    </div>
  );
}
