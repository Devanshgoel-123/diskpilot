import { render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { Schedule } from "@/lib/types";

const schedule: Schedule = { rescan: "weekly", reminder: false, lastReminderMs: null };
vi.mock("@/lib/api", () => ({
  api: {
    getSchedule: () => Promise.resolve(schedule),
    setSchedule: (s: Schedule) => Promise.resolve(s),
    sendTestReminder: () => Promise.resolve(null),
  },
  errorMessage: (e: unknown) => String(e),
}));
const isEnabled = vi.fn(() => Promise.resolve(false));
vi.mock("@tauri-apps/plugin-autostart", () => ({
  isEnabled: () => isEnabled(),
  enable: () => Promise.resolve(),
  disable: () => Promise.resolve(),
}));
vi.mock("@tauri-apps/plugin-notification", () => ({
  isPermissionGranted: () => Promise.resolve(false),
  requestPermission: () => Promise.resolve("denied"),
}));
const openUrl = vi.fn();
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: (u: string) => openUrl(u) }));

import { useApp } from "@/lib/store";

import { BackgroundSettings } from "./BackgroundSettings";
import { UpdatesSettings } from "./UpdatesSettings";

beforeEach(() => {
  isEnabled.mockClear();
  openUrl.mockClear();
  useApp.setState({
    env: {
      homeDir: "C:\\Users\\a",
      os: "windows",
      arch: "x86_64",
      appVersion: "0.6.9",
      readOnly: false,
      updateBlocked: null,
      storeManaged: true,
    },
  });
});

describe("Settings in the Microsoft Store version", () => {
  it("sends updates to the Store instead of checking GitHub", () => {
    render(<UpdatesSettings />);
    expect(screen.getByText("Updates from the Microsoft Store")).toBeInTheDocument();
    expect(screen.queryByRole("switch", { name: "Check for updates automatically" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Check for updates" })).toBeNull();
    screen.getByRole("button", { name: "Open the Store" }).click();
    expect(openUrl).toHaveBeenCalledWith("ms-windows-store://downloadsandupdates");
  });

  it("does not offer opening at sign-in, or ask for it", async () => {
    render(<BackgroundSettings />);
    await waitFor(() =>
      expect(screen.getByRole("combobox", { name: "Rescan automatically" })).toBeEnabled(),
    );
    expect(screen.queryByRole("switch", { name: /Open at/ })).toBeNull();
    expect(screen.queryByText(/so they continue after you restart/)).toBeNull();
    expect(isEnabled).not.toHaveBeenCalled();
  });
});
