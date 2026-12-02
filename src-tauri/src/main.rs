// Prevents an additional console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `DiskPilot mcp`: serve AI coding agents over stdio, without a window.
    if diskpilot_lib::mcp::requested() {
        std::process::exit(diskpilot_lib::mcp::serve_stdio());
    }
    diskpilot_lib::run()
}
