//! DiskPilot as an MCP server for AI coding agents.
//!
//! `DiskPilot mcp` speaks the Model Context Protocol over stdin and stdout
//! instead of opening a window, so Claude Code, Codex, Cursor and
//! Antigravity can ask what is using the disk. It answers with the same
//! read-only tools as the in-app assistant, from the scan DiskPilot saved
//! last, with the same privacy rules: paths are shown from `~`, private
//! areas (Mail, Messages, Photos and so on) only as totals, and file
//! contents are never read.
//!
//! Nothing here can change the disk. Cleaning up stays in DiskPilot, where
//! the user previews and confirms each item.
//!
//! Messages are newline-delimited JSON-RPC 2.0. Logs go to stderr only:
//! anything else on stdout would break the protocol.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use serde_json::{json, Value};

use crate::assistant::tools::{self, ToolContext, HIGHLIGHT_TOOL};
use crate::classifier::Classifier;
use crate::devtools;
use crate::scanner::now_ms;
use crate::state::ScanSlot;

/// The command-line argument that starts the server.
pub const ARG: &str = "mcp";

/// The name agents list the server under.
pub const SERVER_NAME: &str = "diskpilot";

/// Protocol versions this server speaks, newest first.
const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// How long a developer-tools analysis is reused before it runs again.
const DEVTOOLS_TTL: Duration = Duration::from_secs(10 * 60);

/// After this long without a message the scan is let go, so an agent
/// session left open holds only a few megabytes. The next question loads it
/// again in under a second.
const IDLE_UNLOAD: Duration = Duration::from_secs(5 * 60);

const INSTRUCTIONS: &str = "DiskPilot's view of this computer's storage, from the last scan the user ran in the DiskPilot app. \
Start with get_storage_overview. Every tool is read-only: to free space, point the user to the recommendation in DiskPilot, \
where they preview and confirm it; never delete the paths yourself. Paths start at the home folder (~). \
Private areas such as Mail, Messages and Photos are shown only as totals.";

/// Was the app started as an MCP server?
pub fn requested() -> bool {
    std::env::args().nth(1).as_deref() == Some(ARG)
}

/// DiskPilot's data folder, where the app saves its last scan. The same
/// folder Tauri gives the app: `~/Library/Application Support/dev.diskpilot.app`
/// on macOS, `%APPDATA%\dev.diskpilot.app` on Windows.
pub fn data_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("dev.diskpilot.app"))
}

/// Serve on stdin and stdout until the client closes stdin. Returns the
/// process exit code.
pub fn serve_stdio() -> i32 {
    let Some(home) = dirs::home_dir() else {
        eprintln!("diskpilot mcp: could not determine the home folder");
        return 1;
    };
    let mut server = Server::new(home, data_dir());
    // Stdin is read on its own thread so the loop below can notice when the
    // agent has gone quiet and let go of the scan.
    let (tx, rx) = std::sync::mpsc::channel::<std::io::Result<String>>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let failed = line.is_err();
            if tx.send(line).is_err() || failed {
                return;
            }
        }
    });
    let mut stdout = std::io::stdout().lock();
    loop {
        let line = match rx.recv_timeout(IDLE_UNLOAD) {
            Ok(Ok(line)) => line,
            Ok(Err(e)) => {
                eprintln!("diskpilot mcp: could not read stdin: {e}");
                return 1;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                server.unload();
                continue;
            }
            // The client closed stdin.
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return 0,
        };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = server.handle_line(&line) {
            let sent = serde_json::to_writer(&mut stdout, &reply)
                .map_err(std::io::Error::from)
                .and_then(|_| stdout.write_all(b"\n"))
                .and_then(|_| stdout.flush());
            if sent.is_err() {
                // The client went away.
                return 0;
            }
        }
    }
}

/// Snapshot file identity: reloaded when the app saves a new scan.
type Stamp = (Option<SystemTime>, u64);

pub struct Server {
    home: PathBuf,
    data_dir: Option<PathBuf>,
    slot: ScanSlot,
    stamp: Option<Stamp>,
    devtools_at: Option<Instant>,
}

impl Server {
    pub fn new(home: PathBuf, data_dir: Option<PathBuf>) -> Self {
        Server {
            home,
            data_dir,
            slot: ScanSlot::default(),
            stamp: None,
            devtools_at: None,
        }
    }

    /// Handle one line from the client; `None` for notifications.
    pub fn handle_line(&mut self, line: &str) -> Option<Value> {
        match serde_json::from_str::<Value>(line) {
            Ok(msg) => self.handle(&msg),
            Err(_) => Some(error(Value::Null, -32700, "Parse error")),
        }
    }

    pub fn handle(&mut self, msg: &Value) -> Option<Value> {
        let Some(obj) = msg.as_object() else {
            return Some(error(Value::Null, -32600, "Invalid request"));
        };
        let method = obj.get("method").and_then(Value::as_str);
        let Some(id) = obj.get("id").cloned() else {
            // A notification (initialized, cancelled, ...) or a response to
            // a request we never send: nothing to answer.
            return None;
        };
        let Some(method) = method else {
            return Some(error(id, -32600, "Invalid request"));
        };
        let params = obj.get("params").cloned().unwrap_or(Value::Null);
        Some(match method {
            "initialize" => result(id, initialize(&params)),
            "ping" => result(id, json!({})),
            "tools/list" => result(id, json!({ "tools": tool_list() })),
            "tools/call" => self.call(id, &params),
            _ => error(id, -32601, &format!("Method not found: {method}")),
        })
    }

    fn call(&mut self, id: Value, params: &Value) -> Value {
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return error(id, -32602, "Missing tool name");
        };
        if name == HIGHLIGHT_TOOL || !tool_names().any(|n| n == name) {
            return error(id, -32602, &format!("Unknown tool: {name}"));
        }
        let input = match params.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(v @ Value::Object(_)) => v.clone(),
            Some(_) => return error(id, -32602, "Tool arguments must be an object"),
        };
        self.refresh();
        if matches!(name, "list_recommendations" | "get_dev_tools_report") {
            self.analyze_dev_tools();
        }
        let ctx = ToolContext {
            home: self.home.clone(),
            scan: self.slot.last.clone(),
            recommendations: self.slot.all_recommendations(),
            devtools: self.slot.devtools.clone(),
            disk: crate::disk::disk_info(&self.home).ok(),
        };
        let out = tools::run(&ctx, name, &input);
        result(
            id,
            json!({
                "content": [{ "type": "text", "text": out.content }],
                "isError": out.is_error,
            }),
        )
    }

    /// Forget the loaded scan and analysis; the next tool call reloads them.
    pub fn unload(&mut self) {
        if self.slot.last.is_none() && self.slot.devtools.is_none() {
            return;
        }
        self.slot = ScanSlot::default();
        self.stamp = None;
        self.devtools_at = None;
    }

    /// Load the scan the app saved, again whenever it saves a newer one.
    fn refresh(&mut self) {
        let Some(dir) = self.data_dir.clone() else {
            return;
        };
        let stamp = std::fs::metadata(dir.join(crate::snapshot::FILE_NAME))
            .ok()
            .map(|m| (m.modified().ok(), m.len()));
        if stamp == self.stamp {
            return;
        }
        self.stamp = stamp;
        self.slot = match stamp.and_then(|_| crate::snapshot::load(&dir)) {
            Some(outcome) => crate::commands::restored_slot(&self.home, outcome),
            None => ScanSlot::default(),
        };
        self.devtools_at = None;
    }

    /// The developer-tools analysis, run on first use and again when it is
    /// more than a few minutes old or the scan changed.
    fn analyze_dev_tools(&mut self) {
        if self
            .devtools_at
            .is_some_and(|at| at.elapsed() < DEVTOOLS_TTL)
        {
            return;
        }
        let outcome = self.slot.last.clone();
        let ctx = devtools::Ctx {
            home: &self.home,
            index: outcome.as_ref().map(|o| &o.index),
            summary: outcome.as_ref().map(|o| &o.summary),
            classifier: Classifier::new(&self.home),
            now_ms: now_ms(),
        };
        let (report, recs) = devtools::analyze(&ctx);
        self.slot.devtools = Some(Arc::new(report));
        self.slot.devtools_recommendations = Arc::new(recs);
        self.devtools_at = Some(Instant::now());
    }
}

fn initialize(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = asked
        .filter(|v| PROTOCOL_VERSIONS.contains(v))
        .unwrap_or(PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": {
            "name": SERVER_NAME,
            "title": "DiskPilot",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "instructions": INSTRUCTIONS,
    })
}

fn title(name: &str) -> &'static str {
    match name {
        "get_storage_overview" => "Storage overview",
        "list_recommendations" => "Cleanup recommendations",
        "find_largest" => "Largest files and folders",
        "list_folder" => "Folder contents",
        "get_dev_tools_report" => "Developer tools storage",
        "get_docker_usage" => "Docker disk usage",
        _ => "DiskPilot",
    }
}

/// The assistant's tools, minus the one that only makes sense inside the
/// app's chat, in MCP's shape.
fn tool_list() -> Vec<Value> {
    let defs = tools::definitions();
    defs.as_array()
        .into_iter()
        .flatten()
        .filter(|d| d["name"] != HIGHLIGHT_TOOL)
        .map(|d| {
            let name = d["name"].as_str().unwrap_or_default();
            let description = d["description"].as_str().unwrap_or_default();
            json!({
                "name": name,
                "title": title(name),
                "description": description,
                "inputSchema": d["input_schema"],
                "annotations": {
                    "title": title(name),
                    "readOnlyHint": true,
                    "destructiveHint": false,
                    "idempotentHint": true,
                    // Docker usage asks the local Docker daemon; nothing
                    // leaves the computer.
                    "openWorldHint": false,
                },
            })
        })
        .collect()
}

fn tool_names() -> impl Iterator<Item = String> {
    tool_list()
        .into_iter()
        .filter_map(|t| t["name"].as_str().map(str::to_string))
}

fn result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Where this copy of DiskPilot is, for agents' config files.
pub fn command_path() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .map(|p| p.canonicalize().unwrap_or(p))
}

/// Is `path` this program? Used to recognize DiskPilot's own entry in an
/// agent's config.
pub fn is_diskpilot_command(command: &str) -> bool {
    // Split on both separators: a config can name a Windows path while
    // this runs anywhere.
    let file = command.rsplit(['/', '\\']).next().unwrap_or(command);
    let file = file.to_lowercase();
    file == "diskpilot" || file == "diskpilot.exe"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> (tempfile::TempDir, Server) {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let data = tmp.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let s = Server::new(home, Some(data));
        (tmp, s)
    }

    fn req(id: i64, method: &str, params: Value) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
    }

    #[test]
    fn initialize_agrees_on_a_version() {
        let (_t, mut s) = server();
        let r = s
            .handle(&req(1, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}})))
            .unwrap();
        assert_eq!(r["id"], 1);
        assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(r["result"]["serverInfo"]["name"], "diskpilot");
        assert!(r["result"]["capabilities"]["tools"].is_object());

        // A version we do not know gets our newest one.
        let r = s
            .handle(&req(
                2,
                "initialize",
                json!({"protocolVersion": "1999-01-01"}),
            ))
            .unwrap();
        assert_eq!(r["result"]["protocolVersion"], PROTOCOL_VERSIONS[0]);
    }

    #[test]
    fn notifications_get_no_answer() {
        let (_t, mut s) = server();
        assert!(s
            .handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .is_none());
    }

    #[test]
    fn tools_are_read_only_and_leave_out_the_chat_only_tool() {
        let (_t, mut s) = server();
        let r = s.handle(&req(1, "tools/list", json!({}))).unwrap();
        let tools = r["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 6);
        for t in tools {
            assert_ne!(t["name"], HIGHLIGHT_TOOL);
            assert_eq!(t["inputSchema"]["type"], "object");
            assert_eq!(t["annotations"]["readOnlyHint"], true);
            assert_eq!(t["annotations"]["destructiveHint"], false);
        }
        let r = s
            .handle(&req(
                2,
                "tools/call",
                json!({"name": HIGHLIGHT_TOOL, "arguments": {"ids": ["x"]}}),
            ))
            .unwrap();
        assert_eq!(r["error"]["code"], -32602);
    }

    #[test]
    fn without_a_saved_scan_tools_say_so() {
        let (_t, mut s) = server();
        let r = s
            .handle(&req(
                1,
                "tools/call",
                json!({"name": "get_storage_overview"}),
            ))
            .unwrap();
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("No scan has been run yet"), "{text}");
        assert_eq!(r["result"]["isError"], false);
    }

    #[test]
    fn bad_input_gets_json_rpc_errors() {
        let (_t, mut s) = server();
        assert_eq!(s.handle_line("{not json").unwrap()["error"]["code"], -32700);
        assert_eq!(s.handle(&json!([1, 2])).unwrap()["error"]["code"], -32600);
        assert_eq!(
            s.handle(&req(1, "resources/list", json!({}))).unwrap()["error"]["code"],
            -32601
        );
        assert_eq!(
            s.handle(&req(2, "tools/call", json!({"name": "nope"})))
                .unwrap()["error"]["code"],
            -32602
        );
        assert_eq!(
            s.handle(&req(
                3,
                "tools/call",
                json!({"name": "list_folder", "arguments": [1]})
            ))
            .unwrap()["error"]["code"],
            -32602
        );
    }

    #[test]
    fn a_saved_scan_is_let_go_when_idle_and_loaded_again() {
        let (tmp, mut s) = server();
        let home = tmp.path().join("home");
        std::fs::write(home.join("big.bin"), vec![0u8; 64 * 1024]).unwrap();
        let opts = crate::scanner::ScanOptions::new("t", &home, &home);
        let outcome = crate::scanner::scan(&opts, &Default::default(), &|_| {}).unwrap();
        crate::snapshot::save(&tmp.path().join("data"), &outcome).unwrap();

        let overview = |s: &mut Server| {
            let r = s
                .handle(&req(
                    1,
                    "tools/call",
                    json!({"name": "get_storage_overview"}),
                ))
                .unwrap();
            r["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .to_string()
        };
        assert!(!overview(&mut s).contains("No scan has been run yet"));
        assert!(s.slot.last.is_some());
        s.unload();
        assert!(s.slot.last.is_none());
        assert!(!overview(&mut s).contains("No scan has been run yet"));
    }

    #[test]
    fn recognizes_its_own_command() {
        assert!(is_diskpilot_command(
            "/Applications/DiskPilot.app/Contents/MacOS/DiskPilot"
        ));
        assert!(is_diskpilot_command(
            r"C:\Program Files\DiskPilot\diskpilot.exe"
        ));
        assert!(!is_diskpilot_command("npx"));
    }
}
