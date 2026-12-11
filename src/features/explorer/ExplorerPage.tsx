import { ArrowUp, ChevronRight, File, Folder, FolderTree, Link2, Search } from "lucide-react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";

import { PageHeader } from "@/components/layout/PageHeader";
import { StorageTabs } from "@/features/storage/StorageTabs";
import { CategoryBadge } from "@/components/shared/CategoryBadge";
import { DetailsPanel } from "@/components/shared/DetailsPanel";
import { EmptyState } from "@/components/shared/EmptyState";
import { SizeBar } from "@/components/shared/SizeBar";
import { TierBadge } from "@/components/shared/TierBadge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { CleanupDialog } from "@/features/recommendations/CleanupDialog";
import { api, errorMessage } from "@/lib/api";
import { ALL_CATEGORIES, CATEGORY_META } from "@/lib/categories";
import { formatBytes, formatCount, formatPercent, formatRelative, tildify } from "@/lib/format";
import { joinPath, relativeParts } from "@/lib/paths";
import { words } from "@/lib/platform";
import { useApp } from "@/lib/store";
import type {
  Category,
  CleanupRecord,
  DirectoryEntry,
  DirectoryListing,
  Recommendation,
} from "@/lib/types";
import { cn } from "@/lib/utils";

import { AppIcon } from "@/components/shared/AppIcon";
import { CategorySelect } from "@/components/shared/CategorySelect";
import { SortHeader } from "@/components/shared/SortHeader";
import { FolderSummary } from "./FolderSummary";
import { recommendationsUnder } from "./underPath";
import { type SortKey, sortEntries } from "./sorting";

/** Height of a row in the folder table, in pixels (Tailwind h-8). */
const ROW_HEIGHT = 32;

function EntryIcon({ entry }: { entry: DirectoryEntry }) {
  const cls = "size-3.5 shrink-0";
  if (entry.kind === "directory")
    return (
      <AppIcon
        path={entry.path}
        fallback={<Folder className={cn(cls, "text-accent")} aria-hidden />}
      />
    );
  if (entry.kind === "symlink")
    return <Link2 className={cn(cls, "text-subtle-foreground")} aria-hidden />;
  return <File className={cn(cls, "text-subtle-foreground")} aria-hidden />;
}

/** Actionable recommendations by path, for the Cleanup column. */
function useCleanupIndex() {
  const recommendations = useApp((s) => s.recommendations);
  return useMemo(() => recommendations.filter((r) => r.methods.length > 0), [recommendations]);
}

/**
 * The item's own tier if DiskPilot recommends it, otherwise how much inside
 * it is recommended. Either opens those recommendations for review. Empty
 * when there is nothing to clean up.
 */
function CleanupCell({
  entry,
  index,
  onReview,
}: {
  entry: DirectoryEntry;
  index: Recommendation[];
  onReview: (ids: string[]) => void;
}) {
  const own = index.find((r) => r.path === entry.path);
  const inside = own ? [] : recommendationsUnder(entry.path, index);
  if (!own && !inside.length) return null;
  const ids = own ? [own.id] : inside.map((r) => r.id);
  const bytes = inside.reduce((a, r) => a + r.estimatedReclaimBytes, 0);
  return (
    <button
      type="button"
      onClick={(ev) => {
        ev.stopPropagation();
        onReview(ids);
      }}
      onDoubleClick={(ev) => ev.stopPropagation()}
      className="-mx-1 rounded px-1 py-0.5 text-left hover:bg-hover"
      title={
        own
          ? "Review this recommendation"
          : `Review ${inside.length} recommendation${inside.length === 1 ? "" : "s"} inside this folder`
      }
    >
      {own ? (
        <TierBadge tier={own.tier} />
      ) : (
        <span className="text-xs text-muted-foreground">
          <span className="tabular text-foreground">{formatBytes(bytes)}</span> inside
        </span>
      )}
    </button>
  );
}

/** Whether the event started on a row's checkbox, which only ticks the row. */
const onCheckbox = (ev: { target: EventTarget }) =>
  ev.target instanceof HTMLInputElement && ev.target.type === "checkbox";

function Breadcrumbs({
  listing,
  home,
  onNavigate,
}: {
  listing: DirectoryListing;
  home: string | undefined;
  onNavigate: (path: string) => void;
}) {
  const root = listing.scanRoot;
  // Names below the scan root; works with `/Users/me` as well as `C:\` or `D:\Data`.
  const rel = relativeParts(listing.path, root) ?? [];
  const crumbs = [{ label: tildify(root, home), path: root }];
  let acc = root;
  for (const part of rel) {
    acc = joinPath(acc, part);
    crumbs.push({ label: part, path: acc });
  }
  return (
    <nav aria-label="Folder path" className="flex min-w-0 items-center gap-0.5 overflow-hidden">
      {crumbs.map((c, i) => {
        const last = i === crumbs.length - 1;
        return (
          <span key={c.path} className="flex min-w-0 items-center gap-0.5">
            {i > 0 ? (
              <ChevronRight className="size-3 shrink-0 text-subtle-foreground" aria-hidden />
            ) : null}
            <button
              type="button"
              onClick={() => onNavigate(c.path)}
              disabled={last}
              className={cn(
                "truncate rounded px-1 py-0.5 font-mono text-xs",
                last
                  ? "text-foreground"
                  : "text-muted-foreground hover:bg-hover hover:text-foreground",
              )}
            >
              {c.label}
            </button>
          </span>
        );
      })}
    </nav>
  );
}

export function ExplorerPage() {
  const { summary, env, explorerPath, scanning, startScan, browse, review } = useApp(
    useShallow((s) => ({
      summary: s.summary,
      env: s.env,
      explorerPath: s.explorerPath,
      scanning: s.scanning,
      startScan: s.startScan,
      browse: s.browse,
      review: s.reviewInRecommendations,
    })),
  );
  const home = env?.homeDir;
  const requested = explorerPath ?? summary?.root ?? null;
  const [listing, setListing] = useState<DirectoryListing | null>(null);
  const [error, setError] = useState<{ path: string; message: string } | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState<Category | "all">("all");
  const [sort, setSort] = useState<{ key: SortKey; desc: boolean }>({ key: "size", desc: true });
  // Items ticked for removal, from any folder of this scan, with their sizes.
  // Tied to the scan they were picked in, so a new scan starts with none.
  const [picked, setPicked] = useState<{ scan: string | null; items: Map<string, number> }>({
    scan: null,
    items: new Map(),
  });
  const [dialog, setDialog] = useState(false);
  // Bumped after a cleanup so the folder is listed again without what went.
  const [reload, setReload] = useState(0);

  // Fetch the listing whenever the requested folder (or the scan) changes.
  // State is only set from async callbacks.
  useEffect(() => {
    if (!summary || !requested) return;
    let live = true;
    api
      .listDirectory(requested)
      .then((l) => {
        if (!live) return;
        setListing(l);
        setError(null);
        setSelected(null);
      })
      .catch((e: unknown) => live && setError({ path: requested, message: errorMessage(e) }));
    return () => {
      live = false;
    };
  }, [summary, requested, reload]);

  const loading = !!requested && listing?.path !== requested && error?.path !== requested;
  const load = useCallback((path: string) => browse(path), [browse]);

  const entries = useMemo(() => {
    if (!listing) return [];
    const q = query.trim().toLowerCase();
    const filtered = listing.entries.filter(
      (e) =>
        (!q || e.name.toLowerCase().includes(q)) &&
        (category === "all" || e.classification.category === category),
    );
    return sortEntries(filtered, sort.key, sort.desc);
  }, [listing, query, category, sort]);

  // Only the rows in view (plus a margin) are rendered: a folder can list
  // 1,000 items, and drawing them all made opening Storage take ~190 ms on a
  // slow CPU. Rows have a fixed height.
  const scrollRef = useRef<HTMLDivElement>(null);
  // The app does not use the React Compiler, so its memoization warning does not apply.
  // eslint-disable-next-line react-hooks/incompatible-library
  const virtual = useVirtualizer({
    count: entries.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 12,
    initialRect: { width: 0, height: 800 },
  });
  const rows = virtual.getVirtualItems();
  const pad = {
    top: rows[0]?.start ?? 0,
    bottom: rows.length ? virtual.getTotalSize() - (rows[rows.length - 1]?.end ?? 0) : 0,
  };

  const cleanup = useCleanupIndex();
  // Bars show each item's share of the folder, so a small item reads as small
  // rather than as an empty bar next to one huge sibling.
  const folderBytes = listing?.bytes ?? 0;
  const presentCategories = useMemo(
    () =>
      ALL_CATEGORIES.filter((c) => listing?.entries.some((e) => e.classification.category === c)),
    [listing],
  );

  const scanId = summary?.id ?? null;
  const chosen = useMemo(
    () => (picked.scan === scanId ? picked.items : new Map<string, number>()),
    [picked, scanId],
  );
  // Links are never followed or removed, so they cannot be ticked.
  const pickable = useMemo(() => entries.filter((e) => e.kind !== "symlink"), [entries]);
  const inFolder = useMemo(() => new Set(listing?.entries.map((e) => e.path)), [listing]);
  const { chosenPaths, chosenBytes, elsewhere } = useMemo(() => {
    const paths = [...chosen.keys()];
    return {
      chosenPaths: paths,
      chosenBytes: [...chosen.values()].reduce((a, b) => a + b, 0),
      elsewhere: paths.filter((p) => !inFolder.has(p)).length,
    };
  }, [chosen, inFolder]);
  const pickedHere = useMemo(
    () => pickable.filter((e) => chosen.has(e.path)).length,
    [pickable, chosen],
  );
  const allPicked = pickable.length > 0 && pickedHere === pickable.length;
  const somePicked = pickedHere > 0;

  const update = (change: (items: Map<string, number>) => void) =>
    setPicked(() => {
      const items = new Map(chosen);
      change(items);
      return { scan: scanId, items };
    });
  const togglePick = (e: DirectoryEntry) =>
    update((items) => {
      if (items.has(e.path)) items.delete(e.path);
      else items.set(e.path, e.bytes ?? 0);
    });
  const togglePickAll = () =>
    update((items) => {
      for (const e of pickable) {
        if (allPicked) items.delete(e.path);
        else items.set(e.path, e.bytes ?? 0);
      }
    });
  const createPlan = useCallback(() => api.planStorageCleanup(chosenPaths), [chosenPaths]);
  const finished = (record: CleanupRecord) => {
    const done = new Set(record.items.filter((i) => i.status === "succeeded").map((i) => i.target));
    update((items) => {
      for (const p of done) items.delete(p);
    });
    if (done.size) {
      setSelected(null);
      setReload((n) => n + 1);
    }
  };

  const toggleSort = (key: SortKey) =>
    setSort((s) => (s.key === key ? { key, desc: !s.desc } : { key, desc: key !== "name" }));

  const open = (entry: DirectoryEntry) => {
    if (entry.kind === "directory") load(entry.path);
  };

  if (!summary) {
    return (
      <>
        <PageHeader title="Storage" actions={<StorageTabs />} />
        <EmptyState
          className="flex-1 justify-center"
          icon={FolderTree}
          title={scanning ? "Scanning…" : "No scan yet"}
          description="Browse folders by size once a scan has finished. Folder sizes come from the scan; nothing is modified."
          action={scanning ? null : <Button onClick={() => void startScan()}>Start scan</Button>}
        />
      </>
    );
  }

  return (
    <>
      <PageHeader
        title="Storage"
        actions={<StorageTabs />}
        description={`What fills each folder, and what in it can go. Open a folder with a double-click or ${words().enterKey}.`}
      />
      <div className="flex min-h-0 flex-1">
        <div className="flex min-w-0 flex-1 flex-col">
          <div className="flex shrink-0 items-center gap-2 border-b border-border px-4 py-2">
            <Button
              variant="ghost"
              size="icon"
              aria-label="Up one folder"
              disabled={!listing?.parent}
              onClick={() => listing?.parent && load(listing.parent)}
            >
              <ArrowUp />
            </Button>
            {listing ? <Breadcrumbs listing={listing} home={home} onNavigate={load} /> : null}
            <div className="ml-auto flex shrink-0 items-center gap-2">
              <div className="relative w-48">
                <Search
                  className="pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-subtle-foreground"
                  aria-hidden
                />
                <Input
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  placeholder="Filter by name"
                  data-filter
                  className="pl-7"
                  aria-label="Filter by name"
                />
              </div>
              <CategorySelect value={category} onChange={setCategory} options={presentCategories} />
            </div>
          </div>

          {listing ? (
            <FolderSummary listing={listing} cleanup={cleanup} onOpen={open} onReview={review} />
          ) : null}

          <div ref={scrollRef} className="min-h-0 flex-1 overflow-auto">
            {error ? <p className="px-4 py-6 text-xs text-critical">{error.message}</p> : null}
            {loading && !listing ? (
              <div className="space-y-2 p-4">
                {Array.from({ length: 8 }, (_, i) => (
                  <Skeleton key={i} className="h-6 w-full" />
                ))}
              </div>
            ) : null}
            {listing ? (
              <table className="w-full table-fixed border-collapse text-[13px]">
                <thead className="sticky top-0 z-10 bg-background">
                  <tr className="border-b border-border text-left text-xs text-muted-foreground">
                    <th className="w-9 py-2 pl-4 font-normal">
                      <input
                        type="checkbox"
                        checked={allPicked}
                        ref={(el) => {
                          if (el) el.indeterminate = somePicked && !allPicked;
                        }}
                        onChange={togglePickAll}
                        disabled={pickable.length === 0}
                        aria-label={
                          allPicked
                            ? "Clear selection in this folder"
                            : "Select everything in this folder"
                        }
                        className="size-3.5 align-middle accent-[var(--accent)]"
                      />
                    </th>
                    <SortHeader
                      label="Name"
                      k="name"
                      sort={sort}
                      onSort={toggleSort}
                      className="pl-1"
                    />
                    <SortHeader
                      label="Size"
                      k="size"
                      sort={sort}
                      onSort={toggleSort}
                      className="w-48"
                      align="right"
                    />
                    <SortHeader
                      label="Files"
                      k="files"
                      sort={sort}
                      onSort={toggleSort}
                      className="hidden w-20 lg:table-cell"
                      align="right"
                    />
                    <SortHeader
                      label="Modified"
                      k="modified"
                      sort={sort}
                      onSort={toggleSort}
                      className="w-28"
                    />
                    <th className="hidden w-40 px-2 py-2 font-normal lg:table-cell">Category</th>
                    <th className="w-36 px-2 py-2 pr-4 font-normal">Cleanup</th>
                  </tr>
                </thead>
                <tbody>
                  {pad.top > 0 ? <tr aria-hidden style={{ height: pad.top }} /> : null}
                  {rows.map((v) => {
                    const e = entries[v.index];
                    if (!e) return null;
                    return (
                      <tr
                        key={e.path}
                        tabIndex={0}
                        aria-selected={selected === e.path}
                        onClick={(ev) => !onCheckbox(ev) && setSelected(e.path)}
                        onDoubleClick={(ev) => !onCheckbox(ev) && open(e)}
                        onKeyDown={(ev) => {
                          if (onCheckbox(ev)) return;
                          if (ev.key === "Enter") open(e);
                          if (ev.key === " ") {
                            ev.preventDefault();
                            setSelected(e.path);
                          }
                        }}
                        className={cn(
                          "h-8 border-b border-border/60 outline-none hover:bg-hover/60 focus-visible:bg-hover",
                          selected === e.path && "bg-accent-soft hover:bg-accent-soft",
                        )}
                      >
                        <td className="pl-4">
                          <input
                            type="checkbox"
                            checked={chosen.has(e.path)}
                            disabled={e.kind === "symlink"}
                            onChange={() => togglePick(e)}
                            aria-label={`Select ${e.name}`}
                            title={
                              e.kind === "symlink"
                                ? "Links are never followed or removed by DiskPilot."
                                : undefined
                            }
                            className="size-3.5 align-middle accent-[var(--accent)]"
                          />
                        </td>
                        <td className="truncate pr-2 pl-1">
                          <span className="flex min-w-0 items-center gap-2">
                            <EntryIcon entry={e} />
                            <span className="truncate" title={e.name}>
                              {e.name}
                            </span>
                          </span>
                        </td>
                        <td className="px-2">
                          <div className="flex items-center gap-2">
                            <SizeBar
                              value={e.bytes}
                              max={folderBytes}
                              color={CATEGORY_META[e.classification.category].color}
                              className="w-16"
                            />
                            <span className="tabular w-10 text-right text-2xs text-subtle-foreground">
                              {e.bytes != null && folderBytes > 0
                                ? formatPercent(e.bytes, folderBytes)
                                : ""}
                            </span>
                            <span className="tabular ml-auto">{formatBytes(e.bytes)}</span>
                          </div>
                        </td>
                        <td className="tabular hidden px-2 text-right text-xs text-muted-foreground lg:table-cell">
                          {e.kind === "directory" ? formatCount(e.fileCount) : ""}
                        </td>
                        <td className="truncate px-2 text-xs text-muted-foreground">
                          {formatRelative(e.modifiedMs)}
                        </td>
                        <td
                          className="hidden truncate px-2 lg:table-cell"
                          title={`${e.classification.label}. ${e.classification.explanation}`}
                        >
                          {e.classification.category === "unknown" ? (
                            <span className="text-xs text-subtle-foreground">—</span>
                          ) : (
                            <CategoryBadge category={e.classification.category} />
                          )}
                        </td>
                        <td className="px-2 pr-4">
                          <CleanupCell entry={e} index={cleanup} onReview={review} />
                        </td>
                      </tr>
                    );
                  })}
                  {pad.bottom > 0 ? <tr aria-hidden style={{ height: pad.bottom }} /> : null}
                </tbody>
              </table>
            ) : null}
            {listing && entries.length === 0 ? (
              <p className="px-4 py-6 text-xs text-muted-foreground">
                {listing.entries.length ? "No items match the filter." : "This folder is empty."}
              </p>
            ) : null}
            {listing && listing.omittedCount > 0 ? (
              <p className="px-4 py-3 text-xs text-subtle-foreground">
                {formatCount(listing.omittedCount)} smaller items (
                {formatBytes(listing.omittedBytes)}) are not listed.
              </p>
            ) : null}
          </div>
          <div className="flex shrink-0 items-center gap-3 border-t border-border bg-panel px-4 py-2.5">
            <p className="min-w-0 flex-1 truncate text-xs text-muted-foreground" aria-live="polite">
              {chosen.size
                ? `${formatCount(chosen.size)} selected${
                    elsewhere ? ` (${formatCount(elsewhere)} in other folders)` : ""
                  } · about ${formatBytes(chosenBytes)} freed once the ${words().trash} is emptied`
                : `Tick files and folders you no longer need. They go to the ${words().trash} after you review them.`}
            </p>
            {chosen.size ? (
              <Button variant="ghost" onClick={() => setPicked({ scan: scanId, items: new Map() })}>
                Clear
              </Button>
            ) : null}
            <Button disabled={chosen.size === 0} onClick={() => setDialog(true)}>
              Review {chosen.size || ""} item{chosen.size === 1 ? "" : "s"}…
            </Button>
          </div>
        </div>
        {selected ? <DetailsPanel path={selected} onClose={() => setSelected(null)} /> : null}
      </div>
      {dialog ? (
        <CleanupDialog
          open={dialog}
          ids={chosenPaths}
          allowedMethods={["trash"]}
          createPlan={createPlan}
          onOpenChange={setDialog}
          onFinished={finished}
        />
      ) : null}
    </>
  );
}
