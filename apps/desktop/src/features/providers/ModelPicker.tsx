import { Suspense, lazy, useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import {
  EFFORT_LEVELS,
  evaluateDeviceFollowsModel,
  normalizeEffortLevel,
  providerFamilyLabel,
  providerFamilyOf,
  searchPickerModels,
  visibleProviderFamilies,
  type ProviderFamily,
} from "@opensecond/client-sync/modelPicker";
import type { ModelKey, PickerChange, PickerInstance, PickerModel, PickerPage, UnavailableModel } from "@/api/types.ts";
import { Icon, Switch, useToast, type IconName } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { changePicker } from "./pickerStore.ts";
import { ProviderGlyph, providerMarkKind } from "./ProviderGlyph.tsx";
import { accountColors, ProviderMark } from "./ProviderMark.tsx";
import { instanceKey, optionValue } from "./providerModel.ts";
import type { ProvidersSource } from "./providersStore.ts";
import "./modelPicker.css";

const AddModelsDialog = lazy(() => import("./AddModelsDialog.tsx"));

export interface ModelPickerProps {
  page: PickerPage | null | undefined;
  room: number;
  agentId?: string;
  src: ProvidersSource;
  isMac: boolean;
  /** Models the room's device can't run yet, and whether a guided setup can fix that. */
  unavailable?: UnavailableModel[];
  onSetup: (item: UnavailableModel) => void;
}

type Row = [PickerInstance, PickerModel, string | null];
type Menu = "access" | "runs" | null;
interface PendingMove {
  row: Row;
  set?: { id: string; value: string };
  fromLabel: string;
  toLabel: string;
  nextDevice: string;
}

const same = (a: ModelKey | null | undefined, i: PickerInstance, m: PickerModel) => a?.instanceId === i.id && a.model === m.id;
/** Rows shown before `Show more`: the ones Cmd/Ctrl+1–8 reach. */
const FOLD = 8;

const deviceDisplay = (device: string | null | undefined): string => {
  const trimmed = device?.trim() ?? "";
  return !trimmed || trimmed === "server" ? "Cloud" : trimmed;
};

function orderedModels(i: PickerInstance, orderMap: Record<string, string[]> | undefined): PickerModel[] {
  const order = orderMap?.[i.id];
  if (!order?.length) return i.models;
  const rank = new Map(order.map((id, idx) => [id, idx]));
  return [...i.models].sort((a, b) => (rank.get(a.id) ?? 1e9) - (rank.get(b.id) ?? 1e9));
}

function moveItem<T>(items: readonly T[], from: number, to: number): T[] {
  const next = [...items];
  const [item] = next.splice(from, 1);
  if (item !== undefined) next.splice(to, 0, item);
  return next;
}

interface FootMenuProps {
  id: Exclude<Menu, null>;
  open: Menu;
  setOpen: (m: Menu) => void;
  icon: IconName;
  label: string;
  value: string;
  testId: string;
  children: ReactNode;
}

/** A footer control that opens a small menu above the footer; Escape closes the menu only, not the picker. */
function FootMenu({ id, open, setOpen, icon, label, value, testId, children }: FootMenuProps) {
  const trigger = useRef<HTMLButtonElement>(null);
  const isOpen = open === id;
  const onKey = (e: KeyboardEvent) => {
    if (e.key !== "Escape" || !isOpen) return;
    e.stopPropagation();
    setOpen(null);
    trigger.current?.focus();
  };
  return (
    <div className="mp-fm" onKeyDown={onKey}>
      <button
        ref={trigger}
        type="button"
        data-testid={testId}
        className="mp-ft"
        aria-label={`${label}: ${value}`}
        aria-expanded={isOpen}
        aria-haspopup="true"
        onClick={() => setOpen(isOpen ? null : id)}
      >
        <Icon name={icon} className="h-3.5 w-3.5" />
        <span className="truncate">{value}</span>
        <Icon name="chevron-up" className="mp-caret h-3 w-3" />
      </button>
      {isOpen && <div className="mp-menu">{children}</div>}
    </div>
  );
}

/**
 * The composer's model picker: provider family logo filters, a rail of instances (Favorites first),
 * cross-source search with device labels, star toggles, synced ordering, hidden models, Cmd/Ctrl+1–8,
 * 5-level reasoning options, device-follows-the-model confirmation for active threads, and a footer
 * strip with access mode, runs-on target, + Add models, and Start afresh.
 */
export default function ModelPicker({ page, room, agentId = "main", src, isMac, unavailable, onSetup }: ModelPickerProps) {
  const store = useWorkspaceStoreApi();
  const targetPage = useWorkspace((s) => s.runtime.target);
  const roomTarget = useWorkspace((s) => s.state?.roomTarget);
  const roomRow = useWorkspace((s) => s.state?.rooms?.find((r) => r.id === room));
  const roomMessages = useWorkspace((s) => s.roomMessages[room]);
  const offlineHut = Boolean(roomTarget?.machine && !roomTarget.online);
  const isRunningThread = Boolean(roomRow?.busy || (roomMessages?.length ?? 0) > 0);
  const { pushToast } = useToast();
  const sel = page?.selection;
  // The rail starts on the selected instance (once the page is in), Favorites without one.
  const [picked, setRail] = useState<string | null>(null);
  const [familyFilter, setFamilyFilter] = useState<ProviderFamily | "all">("all");
  const rail = picked ?? sel?.instanceId ?? "";
  const [query, setQuery] = useState("");
  const [hover, setHover] = useState("");
  const [reordering, setReordering] = useState(false);
  const [showHidden, setShowHidden] = useState(false);
  const [dragIdx, setDragIdx] = useState<number | null>(null);
  const [unfolded, setUnfolded] = useState(false);
  const [menu, setMenu] = useState<Menu>(null);
  const [addModelsOpen, setAddModelsOpen] = useState(false);
  const [pendingMove, setPendingMove] = useState<PendingMove | null>(null);
  const railRef = useRef<HTMLDivElement>(null);

  const instances = useMemo(() => page?.instances ?? [], [page?.instances]);
  const favs = page?.favorites ?? [];
  const hidden = page?.hiddenModels ?? [];
  const pools = page?.pools ?? [];
  const colors = accountColors(instances);
  const colorOf = (i: PickerInstance) => colors.get(instanceKey(i));
  const byId = (id: string) => instances.find((i) => i.id === id);
  const isHidden = (i: PickerInstance, m: PickerModel) => hidden.some((h) => same(h, i, m));
  const poolFor = (id: string | null | undefined) =>
    id ? pools.find((p) => p.activeInstanceId === id || (p.memberIds ?? []).includes(id)) : undefined;
  const activePool = poolFor(sel?.instanceId);

  const searchableInstances = useMemo(
    () =>
      instances.map((inst) => ({
        ...inst,
        models: inst.models.map((m) => ({ ...m, label: m.name })),
      })),
    [instances],
  );
  const families = useMemo(() => visibleProviderFamilies(searchableInstances), [searchableInstances]);
  const activeFamily = familyFilter === "all" || families.includes(familyFilter) ? familyFilter : "all";
  const railInstances = useMemo(
    () =>
      activeFamily === "all"
        ? instances
        : instances.filter(
            (inst) => providerFamilyOf({ ...inst, models: inst.models.map((m) => ({ ...m, label: m.name })) }) === activeFamily,
          ),
    [activeFamily, instances],
  );
  const tab = byId(rail);
  const trimmedQuery = query.trim();
  const isSearching = trimmedQuery.length > 0;

  const tabModels = tab ? orderedModels(tab, page?.modelOrder) : [];
  const mapHit = (hit: ReturnType<typeof searchPickerModels<(typeof searchableInstances)[number]>>[number]): Row => {
    const origInst = byId(hit.instance.id) ?? instances.find((i) => i.id === hit.instance.id && i.device === hit.instance.device)!;
    const origModel = origInst.models.find((m) => m.id === hit.model.id) ?? hit.model;
    return [origInst, origModel, hit.deviceLabel];
  };
  const baseRows: Row[] = isSearching
    ? searchPickerModels(searchableInstances, trimmedQuery, activeFamily).map(mapHit)
    : activeFamily !== "all" && (!tab || !railInstances.some((i) => i.id === tab.id))
      ? searchPickerModels(searchableInstances, "", activeFamily).map(mapHit)
      : tab
        ? tabModels.map((m): Row => [tab, m, null])
        : favs.flatMap((f): Row[] => {
            const i = byId(f.instanceId);
            const m = i?.models.find((x) => x.id === f.model);
            return i && m ? [[i, m, null]] : [];
          });

  const hiddenInView = baseRows.filter(([i, m]) => isHidden(i, m)).length;
  const rows = baseRows.filter(([i, m]) => (reordering && showHidden) || !isHidden(i, m));
  // Long lists fold after the rows the shortcuts reach, unless the picked one is further down.
  const foldable = !isSearching && !reordering && rows.length > FOLD + 1;
  const folded = foldable && !unfolded && rows.findIndex(([i, m]) => same(sel, i, m)) < FOLD;
  const shown = folded ? rows.slice(0, FOLD) : rows;

  // The options column follows the picked model and folds away when it takes none; while it shows, a hovered model with options of its own previews them.
  const hovered = rows.find(([i, m]) => `${i.id}/${m.id}` === hover);
  const selRow = instances.flatMap((i): Row[] => i.models.filter((m) => same(sel, i, m)).map((m): Row => [i, m, null]))[0];
  const withOpts = selRow?.[1].options?.length ? selRow : undefined;
  const [hi, hiModel] = (withOpts && hovered?.[1].options?.length ? hovered : withOpts) ?? [];
  const modes = byId(sel?.instanceId ?? "")?.modes ?? [];
  const refused = modes.filter((m) => !m.allowed && m.reason);

  const change = (c: PickerChange, what: string, doneToast?: string) => {
    changePicker(src, room, c, agentId)
      .then(() => {
        if (c.selection || c.startAfresh) return store.getState().refreshRoomState(room);
        return undefined;
      })
      .then(() => {
        if (doneToast) pushToast({ title: doneToast, tone: "info" });
      })
      .catch((err: unknown) =>
        pushToast({ title: `Could not ${what}`, description: err instanceof Error ? err.message : "", tone: "danger" }),
      );
  };
  const missingFor = (i: PickerInstance, m: PickerModel) => (i.available ? undefined : unavailable?.find((u) => u.model === m.id));

  const syncTargetForDevice = (device: string) => {
    const isServer = !device || device === "server";
    const matchedHut = isServer ? undefined : (targetPage?.huts ?? []).find((h) => h.machine === device || h.label === device);
    if (!isServer && targetPage && !matchedHut) return;
    const existingCwd =
      (typeof targetPage?.target === "object" && targetPage.target.cwd ? targetPage.target.cwd : undefined) ||
      roomTarget?.folder?.trim() ||
      undefined;
    const cwd = existingCwd || ".";
    const nextDevice = isServer ? "server" : (matchedHut?.machine ?? device);
    const setFallbackTarget = () => {
      if (!targetPage) return;
      store
        .getState()
        .setRoomTarget(room, { target: matchedHut ? { machine: matchedHut.machine, cwd } : "auto" })
        .catch(() => undefined);
    };

    if (isRunningThread && room > 1 && src.client?.transport && typeof src.client.transport.post === "function") {
      src.client.transport
        .post(`/api/threads/${encodeURIComponent(String(room))}/move-device`, {
          device: nextDevice,
          ...(existingCwd ? { cwd: existingCwd } : {}),
        })
        .then(
          () =>
            store
              .getState()
              .refreshRoomState(room)
              .catch(() => undefined),
          (err: unknown) => {
            const status = typeof err === "object" && err !== null && "status" in err ? Number((err as { status?: unknown }).status) : NaN;
            if (status === 404 || status === 405 || status === 501) setFallbackTarget();
          },
        );
      return;
    }

    setFallbackTarget();
  };

  const applyPick = ([i, m]: Row, set?: { id: string; value: string }, nextDevice?: string) => {
    setPendingMove(null);
    const options = (m.options ?? []).map((o) => ({ id: o.id, value: set?.id === o.id ? set.value : optionValue(o, sel, i.id, m.id) }));
    change({ selection: { instanceId: i.id, model: m.id, options, ...(sel?.mode ? { mode: sel.mode } : {}) } }, "switch model");
    if (nextDevice !== undefined) syncTargetForDevice(nextDevice);
  };

  const pick = (row: Row, set?: { id: string; value: string }) => {
    const [i, m] = row;
    const missing = missingFor(i, m);
    if (missing) return onSetup(missing);
    if (!set && sel) {
      const selInst = byId(sel.instanceId);
      const currentDevice = roomTarget?.machine || selInst?.device || "server";
      const outcome = evaluateDeviceFollowsModel(currentDevice, i.device, isRunningThread);
      if (outcome.action === "confirm_move") {
        setPendingMove({
          row,
          set,
          fromLabel: deviceDisplay(outcome.fromDevice),
          toLabel: deviceDisplay(outcome.toDevice),
          nextDevice: outcome.toDevice,
        });
        return;
      }
      if (outcome.action === "switch_silent") {
        applyPick(row, set, outcome.nextDevice);
        return;
      }
    }
    applyPick(row, set);
  };

  const moveRow = (fromIdx: number, toIdx: number) => {
    if (isSearching || fromIdx === toIdx || toIdx < 0 || toIdx >= rows.length) return;
    const fromRow = rows[fromIdx];
    const toRow = rows[toIdx];
    if (!fromRow || !toRow) return;
    if (!tab) {
      const a = favs.findIndex((f) => same(f, fromRow[0], fromRow[1]));
      const b = favs.findIndex((f) => same(f, toRow[0], toRow[1]));
      if (a >= 0 && b >= 0) change({ favorites: moveItem(favs, a, b) }, "reorder favorites");
      return;
    }
    const ids = tabModels.map((m) => m.id);
    const a = ids.indexOf(fromRow[1].id);
    const b = ids.indexOf(toRow[1].id);
    if (a >= 0 && b >= 0) {
      change({ modelOrder: { ...(page?.modelOrder ?? {}), [tab.id]: moveItem(ids, a, b) } }, "reorder models");
    }
  };

  const toggleHide = ([i, m]: Row) => {
    const nowHidden = isHidden(i, m);
    const next = nowHidden ? hidden.filter((h) => !same(h, i, m)) : [...hidden, { instanceId: i.id, model: m.id }].slice(-128);
    change({ hiddenModels: next }, nowHidden ? "unhide model" : "hide model");
  };

  // The open tab in view, however long the rail.
  useEffect(() => {
    railRef.current?.querySelector('[aria-selected="true"]')?.scrollIntoView?.({ block: "nearest" });
  }, [rail, page]);

  useEffect(() => {
    const onKey = (e: globalThis.KeyboardEvent) => {
      const row = rows[Number(e.key) - 1];
      if ((isMac ? e.metaKey : e.ctrlKey) && /^[1-8]$/.test(e.key) && row) {
        e.preventDefault();
        e.stopPropagation();
        pick(row);
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  });

  const huts = targetPage ? [{ machine: "", label: "Server (auto)", online: true }, ...(targetPage.huts ?? [])] : [];
  const pinnedTo = (machine: string) =>
    machine ? typeof targetPage?.target === "object" && targetPage.target.machine === machine : targetPage?.target === "auto";
  const runsOn = huts.find((h) => pinnedTo(h.machine)) ?? huts[0];
  const setTarget = (machine: string) => {
    setMenu(null);
    store
      .getState()
      .setRoomTarget(room, { target: machine ? { machine, cwd: "." } : "auto" })
      .catch((err: unknown) =>
        pushToast({ title: "Could not change the device", description: err instanceof Error ? err.message : "", tone: "danger" }),
      );
  };
  const currentMode = modes.find((c) => c.mode === sel?.mode);

  const footer = (
    <div className="mp-foot">
      {sel && modes.length > 0 && (
        <FootMenu
          id="access"
          open={menu}
          setOpen={setMenu}
          icon={sel.mode === "full" ? "shield-off" : "shield-check"}
          label="Access"
          value={currentMode?.label ?? "Access"}
          testId="picker-access-trigger"
        >
          <div role="radiogroup" aria-label="Access mode">
            {modes.map((c) => (
              <button
                key={c.mode}
                type="button"
                role="radio"
                className="mp-item"
                aria-checked={sel.mode === c.mode}
                disabled={!c.allowed}
                title={c.reason ?? undefined}
                onClick={() => {
                  setMenu(null);
                  change({ selection: { ...sel, mode: c.mode } }, "change the access mode");
                }}
              >
                {c.label}
                {sel.mode === c.mode && <Icon name="check" className="h-3.5 w-3.5" />}
              </button>
            ))}
            <p className="mp-note">{refused.map((c) => `${c.label}: ${c.reason} `)}Proof approvals still apply.</p>
          </div>
        </FootMenu>
      )}
      {runsOn && (
        <FootMenu
          id="runs"
          open={menu}
          setOpen={setMenu}
          icon={runsOn.machine ? "laptop" : "cpu"}
          label="Runs on"
          value={runsOn.label}
          testId="picker-runs-on-trigger"
        >
          <div role="group" aria-label="Runs on">
            {targetPage?.pinnable === false && <p className="mp-note">{targetPage.why || "This room runs on the server."}</p>}
            {huts.map((hut) => {
              const pinned = pinnedTo(hut.machine);
              return (
                <button
                  key={hut.machine}
                  type="button"
                  className="mp-item"
                  aria-pressed={pinned}
                  disabled={targetPage?.pinnable === false || (!hut.online && !pinned)}
                  title={hut.online ? undefined : "Offline"}
                  onClick={() => setTarget(hut.machine)}
                >
                  <Icon name={hut.machine ? "laptop" : "cpu"} className="h-3.5 w-3.5" />
                  <span className="truncate">{hut.label}</span>
                  {!hut.online && <span className="h-1.5 w-1.5 rounded-full bg-[var(--eh-warn)]" />}
                  {pinned && <Icon name="check" className="h-3.5 w-3.5" />}
                </button>
              );
            })}
            {offlineHut && (
              <button
                type="button"
                className="mp-item"
                onClick={() => {
                  setMenu(null);
                  store
                    .getState()
                    .setRoomTarget(room, { serverOnce: true })
                    .catch((err: unknown) =>
                      pushToast({
                        title: "Fallback request failed",
                        description: err instanceof Error ? err.message : "Request failed",
                        tone: "danger",
                      }),
                    );
                }}
              >
                Answer from server this time
              </button>
            )}
          </div>
        </FootMenu>
      )}
      {activePool && <span data-testid="picker-active-pool" className="mp-tag">{`Pool: ${activePool.label}`}</span>}
      <button
        type="button"
        data-testid="model-picker-add-models"
        className="mp-ft"
        onClick={() => {
          setMenu(null);
          setAddModelsOpen(true);
        }}
      >
        <Icon name="plus" className="h-3.5 w-3.5" />
        Add models
      </button>
      {page && (
        <button
          type="button"
          data-testid="picker-start-afresh"
          className="mp-ft mp-afresh"
          onClick={() => change({ startAfresh: true }, "start afresh", "Next turn will start afresh")}
        >
          <Icon name="rotate-ccw" className="h-3.5 w-3.5" />
          Start afresh
        </button>
      )}
    </div>
  );

  if (!page) {
    return (
      <div className="mp">
        <p className="mp-empty">{page === null ? "Couldn't load this channel's models." : "Loading models…"}</p>
        {footer}
        {addModelsOpen && (
          <Suspense fallback={null}>
            <AddModelsDialog open={addModelsOpen} onOpenChange={setAddModelsOpen} />
          </Suspense>
        )}
      </div>
    );
  }
  const canDrag = reordering && !isSearching;
  return (
    <div className="mp" data-testid="model-picker" data-opts={hiModel ? "" : undefined}>
      {families.length > 0 && (
        <div className="mp-families" role="group" aria-label="Provider families" data-testid="model-picker-family-tabs">
          <button
            type="button"
            className="mp-fam"
            data-testid="model-picker-family-all"
            aria-pressed={activeFamily === "all"}
            onClick={() => {
              setFamilyFilter("all");
              setUnfolded(false);
            }}
          >
            All
          </button>
          {families.map((fam) => (
            <button
              key={fam}
              type="button"
              className="mp-fam"
              data-testid={`model-picker-family-${fam}`}
              aria-pressed={activeFamily === fam}
              onClick={() => {
                setFamilyFilter(fam);
                setUnfolded(false);
                const first = instances.find(
                  (inst) => providerFamilyOf({ ...inst, models: inst.models.map((m) => ({ ...m, label: m.name })) }) === fam,
                );
                if (first) setRail(first.id);
              }}
            >
              <ProviderGlyph kind={providerMarkKind(fam === "other" ? "agent" : fam)} className="h-3.5 w-3.5 shrink-0" />
              <span>{providerFamilyLabel(fam)}</span>
            </button>
          ))}
        </div>
      )}
      {pendingMove && (
        <div className="mp-confirm" role="alertdialog" aria-label="Move session device" data-testid="device-follows-confirm">
          <span className="truncate">{`Move this session from ${pendingMove.fromLabel} to ${pendingMove.toLabel}?`}</span>
          <div className="mp-confirm-btns">
            <button type="button" className="mp-link" data-testid="device-follows-cancel" onClick={() => setPendingMove(null)}>
              Cancel
            </button>
            <button
              type="button"
              className="mp-confirm-go"
              data-testid="device-follows-accept"
              onClick={() => applyPick(pendingMove.row, pendingMove.set, pendingMove.nextDevice)}
            >
              Move &amp; switch
            </button>
          </div>
        </div>
      )}
      <div className="mp-cols">
        <div ref={railRef} className="mp-rail" role="tablist" aria-label="Providers" aria-orientation="vertical">
          {[undefined, ...railInstances].map((i) => {
            const p = poolFor(i?.id);
            const tip = i ? `${i.label} · ${i.device === "server" ? "Server" : i.device}${i.why ? ` · ${i.why}` : ""}` : "Favorites";
            return (
              <button
                key={i ? instanceKey(i) : ""}
                type="button"
                role="tab"
                className="mp-tab"
                title={p ? `${tip} · Pool: ${p.label}` : tip}
                aria-label={tip}
                aria-selected={rail === (i?.id ?? "")}
                data-off={i && !i.available ? "" : undefined}
                onClick={() => {
                  setRail(i?.id ?? "");
                  setHover("");
                  setUnfolded(false);
                }}
              >
                {i ? <ProviderMark instance={i} colors={colorOf(i)} size="rail" /> : <span className="mp-fav">★</span>}
              </button>
            );
          })}
        </div>

        <div className="mp-mid">
          <div className="mp-search">
            <Icon name="search" className="h-3.5 w-3.5" />
            <input
              aria-label="Search models"
              placeholder={isSearching ? "Search all providers & devices…" : `Search ${tab?.label ?? "favorites"}…`}
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
            <button
              type="button"
              data-testid="picker-reorder-toggle"
              className="mp-icon"
              aria-pressed={reordering}
              aria-label={reordering ? "Done reordering" : "Reorder models"}
              onClick={() => setReordering((v) => !v)}
            >
              {reordering ? "Done" : <Icon name="sliders" className="h-3.5 w-3.5" />}
            </button>
          </div>
          {reordering && (
            <div className="mp-bar">
              <span>Drag or use ↑/↓</span>
              {(hiddenInView > 0 || showHidden) && (
                <button
                  type="button"
                  data-testid="picker-show-hidden"
                  className="mp-link"
                  aria-pressed={showHidden}
                  onClick={() => setShowHidden((v) => !v)}
                >
                  {showHidden ? "Hide hidden" : `Show hidden (${hiddenInView})`}
                </button>
              )}
            </div>
          )}
          {!isSearching && tab?.why && <p className="mp-empty">{tab.why}</p>}
          <div className="mp-list" role="listbox" aria-label="Models">
            {shown.map((row, n) => {
              const [i, m, deviceLabel] = row;
              const key = `${i.id}/${m.id}`;
              const fav = favs.some((f) => same(f, i, m));
              const rowHidden = isHidden(i, m);
              const missing = missingFor(i, m);
              const isSel = same(sel, i, m);
              return (
                <div
                  key={key}
                  className="mp-row"
                  data-hi={hover === key ? "" : undefined}
                  data-sel={isSel ? "" : undefined}
                  data-hidden={rowHidden ? "" : undefined}
                  draggable={canDrag}
                  onDragStart={() => canDrag && setDragIdx(n)}
                  onDragEnd={() => setDragIdx(null)}
                  onDragOver={(e) => canDrag && e.preventDefault()}
                  onDrop={() => {
                    if (canDrag && dragIdx !== null) moveRow(dragIdx, n);
                    setDragIdx(null);
                  }}
                  onMouseEnter={() => setHover(key)}
                >
                  {reordering && (
                    <span className="mp-handle" aria-hidden="true">
                      ⋮⋮
                    </span>
                  )}
                  <button
                    type="button"
                    role="option"
                    className="mp-pick"
                    aria-selected={isSel}
                    disabled={!i.available && !missing}
                    onFocus={() => setHover(key)}
                    onClick={() => pick(row)}
                  >
                    <ProviderMark instance={i} colors={colorOf(i)} />
                    <span className="truncate">{m.name}</span>
                    {deviceLabel && (
                      <span className="mp-tag mp-device" data-testid={`picker-hit-device-${i.id}-${m.id}`}>
                        {deviceLabel}
                      </span>
                    )}
                    {rowHidden && <span className="mp-tag">Hidden</span>}
                    {missing && <span className="mp-tag">Set up</span>}
                    {isSel && <Icon name="check" className="mp-check h-3.5 w-3.5" />}
                    {!reordering && n < 8 && <kbd className="mp-kbd">{`${isMac ? "⌘" : "Ctrl+"}${n + 1}`}</kbd>}
                  </button>
                  {reordering && (
                    <>
                      {(
                        [
                          [-1, "up", n === 0, "↑"],
                          [1, "down", n === rows.length - 1, "↓"],
                        ] as const
                      ).map(([d, dir, dis, glyph]) => (
                        <button
                          key={dir}
                          type="button"
                          className="mp-move"
                          aria-label={`Move ${m.name} ${dir}`}
                          disabled={dis || isSearching}
                          onClick={() => moveRow(n, n + d)}
                        >
                          {glyph}
                        </button>
                      ))}
                      <button
                        type="button"
                        className="mp-move"
                        aria-label={`${rowHidden ? "Unhide" : "Hide"} ${m.name}`}
                        title={rowHidden ? "Show in picker" : "Hide from picker"}
                        onClick={() => toggleHide(row)}
                      >
                        <Icon name={rowHidden ? "eye" : "eye-off"} className="h-3.5 w-3.5" />
                      </button>
                    </>
                  )}
                  <button
                    type="button"
                    className="mp-star"
                    aria-pressed={fav}
                    aria-label={`${fav ? "Unstar" : "Star"} ${m.name}`}
                    onClick={() =>
                      change(
                        { favorites: fav ? favs.filter((f) => !same(f, i, m)) : [...favs, { instanceId: i.id, model: m.id }].slice(-32) },
                        "change favorites",
                      )
                    }
                  >
                    {fav ? "★" : "☆"}
                  </button>
                </div>
              );
            })}
            {folded && (
              <button type="button" data-testid="picker-show-more" className="mp-link mp-more" onClick={() => setUnfolded(true)}>
                {`Show more (${rows.length - FOLD})`}
              </button>
            )}
            {!rows.length && <p className="mp-empty">{tab || query ? "No models match." : "Star a model to keep it here."}</p>}
          </div>
        </div>

        {hi && hiModel?.options?.length ? (
          <div className="mp-opts" data-testid="model-options">
            {hiModel.options.map((o) => {
              const v = optionValue(o, sel, hi.id, hiModel.id);
              const isEffort = o.id === "effort" || o.role === "reasoning";
              const normalizedV = isEffort ? normalizeEffortLevel(v) : null;
              const set = (value: string) => pick([hi, hiModel, null], { id: o.id, value });
              return o.kind === "boolean" ? (
                <Switch key={o.id} className="p-2" label={o.label} checked={v === "true"} onCheckedChange={(on) => set(String(on))} />
              ) : (
                <div key={o.id} role="radiogroup" aria-label={o.label} className="flex flex-col">
                  <div className="mp-head">
                    <span>{o.label}</span>
                    <span className="truncate">{hiModel.shortName}</span>
                  </div>
                  {o.choices?.map((c) => {
                    const choiceNorm = isEffort ? normalizeEffortLevel(c.value) : null;
                    const spec = choiceNorm ? EFFORT_LEVELS.find((e) => e.id === choiceNorm) : undefined;
                    const checked = choiceNorm && normalizedV ? choiceNorm === normalizedV : v === c.value;
                    return (
                      <button
                        key={c.value}
                        type="button"
                        role="radio"
                        className="mp-item"
                        aria-checked={checked}
                        onClick={() => set(c.value)}
                      >
                        {spec ? spec.label : c.label}
                        {checked && <Icon name="check" className="h-3.5 w-3.5" />}
                      </button>
                    );
                  })}
                </div>
              );
            })}
          </div>
        ) : null}
      </div>
      {footer}
      {addModelsOpen && (
        <Suspense fallback={null}>
          <AddModelsDialog open={addModelsOpen} onOpenChange={setAddModelsOpen} />
        </Suspense>
      )}
    </div>
  );
}
