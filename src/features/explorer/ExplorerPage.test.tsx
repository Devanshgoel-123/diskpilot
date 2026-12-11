import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "@/lib/api";
import { useApp } from "@/lib/store";
import type {
  Classification,
  CleanupPlan,
  DirectoryEntry,
  DirectoryListing,
  ScanSummary,
} from "@/lib/types";

import { ExplorerPage } from "./ExplorerPage";

// jsdom lays nothing out, so the virtualized table would render no rows.
vi.mock("@tanstack/react-virtual", () => ({
  useVirtualizer: ({ count }: { count: number }) => ({
    getVirtualItems: () =>
      Array.from({ length: count }, (_, index) => ({
        index,
        start: index * 32,
        end: index * 32 + 32,
      })),
    getTotalSize: () => count * 32,
  }),
}));

const cls: Classification = {
  category: "unknown",
  label: "Unknown",
  explanation: "",
  ruleId: "unknown",
  confidence: "low",
  matchedPath: null,
};

const summary = {
  id: "s1",
  root: "/Users/t",
  startedAtMs: 0,
  finishedAtMs: 0,
  durationMs: 0,
  totalBytes: 0,
  fileCount: 0,
  dirCount: 0,
  symlinkCount: 0,
  skippedVolumes: 0,
  errorCount: 0,
  errorSamples: [],
  categories: [],
  largestFiles: [],
  detectedLocations: [],
  heavyDirectories: [],
} as unknown as ScanSummary;

const entry = (name: string, kind: DirectoryEntry["kind"], bytes: number): DirectoryEntry => ({
  name,
  path: `/Users/t/${name}`,
  kind,
  bytes,
  fileCount: kind === "directory" ? 4 : null,
  modifiedMs: null,
  extension: null,
  classification: cls,
});

const listing: DirectoryListing = {
  path: "/Users/t",
  parent: null,
  scanRoot: "/Users/t",
  bytes: 3_000_000_000,
  entries: [
    entry("old-project", "directory", 2_000_000_000),
    entry("movie.mkv", "file", 1_000_000_000),
    entry("shortcut", "symlink", 0),
  ],
  omittedCount: 0,
  omittedBytes: 0,
  classification: cls,
};

const plan = (paths: string[]): CleanupPlan =>
  ({
    id: "p",
    createdAtMs: 0,
    method: "trash",
    items: paths.map((p) => ({
      recommendationId: p,
      title: p.split("/").pop(),
      path: p,
      bytes: 1,
      fileCount: 1,
      tier: "reviewFirst",
      operation: "Move to Trash",
      keepCopy: null,
    })),
    rejected: [],
    totalBytes: paths.length,
    warnings: [],
  }) as unknown as CleanupPlan;

beforeEach(() => {
  vi.restoreAllMocks();
  vi.spyOn(api, "listDirectory").mockResolvedValue(listing);
  vi.spyOn(api, "getItemDetails").mockReturnValue(new Promise(() => {}));
  useApp.setState({ summary, page: "explorer", storageView: "browse", explorerPath: null });
});

describe("Storage: choosing what to remove", () => {
  it("reviews the ticked files and folders through a cleanup plan", async () => {
    const planned = vi
      .spyOn(api, "planStorageCleanup")
      .mockImplementation((paths) => Promise.resolve(plan(paths)));
    render(<ExplorerPage />);
    const review = await screen.findByRole("button", { name: /Review\s+items/ });
    expect(review).toBeDisabled();

    fireEvent.click(screen.getByRole("checkbox", { name: "Select old-project" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Select movie.mkv" }));
    expect(screen.getByText(/2 selected · about 3(\.0+)? GB freed/)).toBeInTheDocument();
    // Ticking a row does not open it as the selected item.
    expect(api.getItemDetails).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Review 2 items…" }));
    await waitFor(() => expect(planned).toHaveBeenCalled());
    expect(planned.mock.calls[0]?.[0].sort()).toEqual([
      "/Users/t/movie.mkv",
      "/Users/t/old-project",
    ]);
  });

  it("selects everything in the folder except links", async () => {
    render(<ExplorerPage />);
    await screen.findByRole("checkbox", { name: "Select old-project" });
    expect(screen.getByRole("checkbox", { name: "Select shortcut" })).toBeDisabled();
    fireEvent.click(screen.getByRole("checkbox", { name: "Select everything in this folder" }));
    expect(screen.getByRole("button", { name: "Review 2 items…" })).toBeEnabled();
    fireEvent.click(screen.getByRole("button", { name: "Clear" }));
    expect(screen.getByRole("button", { name: /Review\s+items/ })).toBeDisabled();
  });

  it("starts with nothing ticked after a new scan", async () => {
    const { rerender } = render(<ExplorerPage />);
    fireEvent.click(await screen.findByRole("checkbox", { name: "Select movie.mkv" }));
    expect(screen.getByRole("button", { name: "Review 1 item…" })).toBeEnabled();
    useApp.setState({ summary: { ...summary, id: "s2" } as ScanSummary });
    rerender(<ExplorerPage />);
    await waitFor(() =>
      expect(screen.getByRole("button", { name: /Review\s+items/ })).toBeDisabled(),
    );
  });
});
