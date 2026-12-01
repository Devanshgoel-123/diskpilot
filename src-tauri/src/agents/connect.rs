//! Adding DiskPilot's own MCP server (`DiskPilot mcp`, see [`crate::mcp`])
//! to an agent, and taking it out again.
//!
//! Each agent gets a `diskpilot` entry in its user-wide MCP config that
//! runs this copy of DiskPilot with the `mcp` argument. The change goes
//! through [`super::edit`], so the file is backed up and rewritten
//! atomically, like every other change DiskPilot makes to an agent. An
//! entry called `diskpilot` that runs something else is never touched.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use toml_edit::Item;

use super::{antigravity, claude, codex, cursor, edit, tilde, Input};
use crate::devtools::Ctx;
use crate::error::AppError;
use crate::mcp::{is_diskpilot_command, ARG, SERVER_NAME};

type Result<T> = std::result::Result<T, AppError>;

/// Whether an agent can use DiskPilot's tools.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskPilotLink {
    pub agent: String,
    pub connected: bool,
    /// The entry runs a DiskPilot other than this one (an older copy, or the
    /// app was moved): connecting again points it here.
    pub outdated: bool,
    /// The config file the entry lives in, with `~` for the home folder.
    pub file: String,
}

enum Format {
    /// `mcpServers` in a JSON file. Claude Code wants `"type": "stdio"`.
    Json { typed: bool },
    /// `[mcp_servers.diskpilot]` in Codex's config.toml.
    Toml,
}

struct Target {
    file: PathBuf,
    format: Format,
}

fn target(ctx: &Ctx, agent: &str) -> Option<Target> {
    let (file, format) = match agent {
        claude::ID => (ctx.home_path(".claude.json"), Format::Json { typed: true }),
        codex::ID => (ctx.home_path(".codex/config.toml"), Format::Toml),
        cursor::ID => (
            ctx.home_path(".cursor/mcp.json"),
            Format::Json { typed: false },
        ),
        antigravity::ID => {
            // Older versions read the second file; use whichever exists.
            let files = [
                ctx.home_path(".gemini/config/mcp_config.json"),
                ctx.home_path(".gemini/antigravity/mcp_config.json"),
            ];
            let file = files
                .iter()
                .find(|f| f.is_file())
                .unwrap_or(&files[0])
                .clone();
            (file, Format::Json { typed: false })
        }
        _ => return None,
    };
    Some(Target { file, format })
}

/// The command of the current `diskpilot` entry, if there is one.
fn current_command(t: &Target) -> Option<String> {
    let text = crate::devtools::read_small(&t.file, 64 * 1024 * 1024)?;
    match t.format {
        Format::Json { .. } => super::parse_jsonc(&text)?
            .get("mcpServers")?
            .get(SERVER_NAME)?
            .get("command")?
            .as_str()
            .map(str::to_string),
        Format::Toml => text
            .parse::<toml_edit::DocumentMut>()
            .ok()?
            .get("mcp_servers")?
            .get(SERVER_NAME)?
            .get("command")?
            .as_str()
            .map(str::to_string),
    }
}

fn same_program(a: &str, b: &Path) -> bool {
    let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    canon(Path::new(a)) == canon(b)
}

/// Where each agent stands. Agents whose config holds a `diskpilot` entry
/// that runs another program are reported as not connected.
pub fn status(ctx: &Ctx, agent: &str, exe: Option<&Path>) -> Option<DiskPilotLink> {
    let t = target(ctx, agent)?;
    let command = current_command(&t).filter(|c| is_diskpilot_command(c));
    Some(DiskPilotLink {
        agent: agent.to_string(),
        connected: command.is_some(),
        outdated: match (&command, exe) {
            (Some(c), Some(exe)) => !same_program(c, exe),
            _ => false,
        },
        file: tilde(&t.file, ctx.home),
    })
}

fn taken(name: &str) -> AppError {
    AppError::Other(format!(
        "This agent already has an MCP server called \u{201c}{name}\u{201d} that is not DiskPilot. Rename or remove it first."
    ))
}

/// Create an empty config if the agent has none yet, readable only by the
/// user. Its folder must exist: the agent is installed.
fn ensure_file(path: &Path, empty: &str) -> Result<()> {
    if path.exists() {
        return Ok(());
    }
    let dir = path
        .parent()
        .ok_or_else(|| AppError::Other("Invalid path".into()))?;
    std::fs::create_dir_all(dir).map_err(|e| AppError::io(dir, &e))?;
    let created = crate::fsmode::create_with(
        std::fs::OpenOptions::new().write(true).create_new(true),
        0o600,
    )
    .open(path);
    match created {
        Ok(mut f) => {
            use std::io::Write;
            f.write_all(empty.as_bytes())
                .map_err(|e| AppError::io(path, &e))
        }
        // The agent created it in the meantime.
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(AppError::io(path, &e)),
    }
}

/// Add DiskPilot to `agent`, or point its entry at `exe` again.
pub fn connect(input: &Input, agent: &str, exe: &Path) -> Result<()> {
    let t = target(input.ctx, agent).ok_or_else(|| AppError::Other("Unknown agent.".into()))?;
    let command = exe.to_string_lossy().into_owned();
    match t.format {
        Format::Json { typed } => {
            ensure_file(&t.file, "{}\n")?;
            edit::edit_json(&t.file, input.data_dir, agent, &|doc| {
                let obj = doc
                    .as_object_mut()
                    .ok_or_else(|| AppError::Other("The config is not a JSON object.".into()))?;
                let servers = obj
                    .entry("mcpServers")
                    .or_insert_with(|| Value::Object(Default::default()))
                    .as_object_mut()
                    .ok_or_else(|| AppError::Other("mcpServers is not a JSON object.".into()))?;
                if let Some(old) = servers.get(SERVER_NAME) {
                    let old_cmd = old.get("command").and_then(Value::as_str).unwrap_or("");
                    if !is_diskpilot_command(old_cmd) {
                        return Err(taken(SERVER_NAME));
                    }
                    if old_cmd == command {
                        return Ok(false);
                    }
                }
                let entry = if typed {
                    json!({ "type": "stdio", "command": command, "args": [ARG], "env": {} })
                } else {
                    json!({ "command": command, "args": [ARG] })
                };
                servers.insert(SERVER_NAME.to_string(), entry);
                Ok(true)
            })?;
        }
        Format::Toml => {
            ensure_file(&t.file, "")?;
            edit::edit_toml(&t.file, input.data_dir, agent, &|doc| {
                let servers = doc
                    .entry("mcp_servers")
                    .or_insert_with(|| {
                        let mut t = toml_edit::Table::new();
                        t.set_implicit(true);
                        Item::Table(t)
                    })
                    .as_table_like_mut()
                    .ok_or_else(|| AppError::Other("mcp_servers is not a table.".into()))?;
                if let Some(old) = servers.get(SERVER_NAME) {
                    let old_cmd = old.get("command").and_then(Item::as_str).unwrap_or("");
                    if !is_diskpilot_command(old_cmd) {
                        return Err(taken(SERVER_NAME));
                    }
                    let on = old.get("enabled").and_then(Item::as_bool).unwrap_or(true);
                    if old_cmd == command && on {
                        return Ok(false);
                    }
                }
                let mut table = toml_edit::Table::new();
                table.insert("command", toml_edit::value(command.as_str()));
                let mut args = toml_edit::Array::new();
                args.push(ARG);
                table.insert("args", toml_edit::value(args));
                servers.insert(SERVER_NAME, Item::Table(table));
                Ok(true)
            })?;
        }
    }
    Ok(())
}

/// Take DiskPilot out of `agent`. Nothing is kept: connecting again writes
/// the same entry.
pub fn disconnect(input: &Input, agent: &str) -> Result<()> {
    let t = target(input.ctx, agent).ok_or_else(|| AppError::Other("Unknown agent.".into()))?;
    if !t.file.exists() {
        return Ok(());
    }
    match t.format {
        Format::Json { .. } => {
            edit::edit_json(&t.file, input.data_dir, agent, &|doc| {
                let Some(servers) = doc.get_mut("mcpServers").and_then(Value::as_object_mut) else {
                    return Ok(false);
                };
                let ours = servers
                    .get(SERVER_NAME)
                    .and_then(|s| s.get("command"))
                    .and_then(Value::as_str)
                    .is_some_and(is_diskpilot_command);
                Ok(ours && servers.shift_remove(SERVER_NAME).is_some())
            })?;
        }
        Format::Toml => {
            edit::edit_toml(&t.file, input.data_dir, agent, &|doc| {
                let Some(servers) = doc.get_mut("mcp_servers").and_then(Item::as_table_like_mut)
                else {
                    return Ok(false);
                };
                let ours = servers
                    .get(SERVER_NAME)
                    .and_then(|s| s.get("command"))
                    .and_then(Item::as_str)
                    .is_some_and(is_diskpilot_command);
                Ok(ours && servers.remove(SERVER_NAME).is_some())
            })?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classifier::Classifier;

    fn with_ctx(home: &Path, f: impl FnOnce(&Input)) {
        let ctx = Ctx {
            home,
            index: None,
            summary: None,
            classifier: Classifier::new(home),
            now_ms: 0,
        };
        let data = home.join(".dp-data");
        std::fs::create_dir_all(&data).unwrap();
        f(&Input {
            ctx: &ctx,
            data_dir: Some(&data),
            tools: &[],
        });
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    const EXE: &str = "/Applications/DiskPilot.app/Contents/MacOS/DiskPilot";

    #[test]
    fn claude_gets_a_stdio_entry_next_to_its_other_servers() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let file = home.join(".claude.json");
        write(
            &file,
            r#"{"mcpServers":{"gh":{"command":"npx"}},"other":1}"#,
        );
        with_ctx(home, |input| {
            connect(input, claude::ID, Path::new(EXE)).unwrap();
            let doc: Value =
                serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            assert_eq!(doc["other"], 1);
            assert_eq!(doc["mcpServers"]["gh"]["command"], "npx");
            let dp = &doc["mcpServers"]["diskpilot"];
            assert_eq!(dp["type"], "stdio");
            assert_eq!(dp["command"], EXE);
            assert_eq!(dp["args"], json!(["mcp"]));

            let s = status(input.ctx, claude::ID, Some(Path::new(EXE))).unwrap();
            assert!(s.connected && !s.outdated);
            assert_eq!(s.file, "~/.claude.json");
            // Another copy of DiskPilot sees the entry as outdated.
            let s = status(input.ctx, claude::ID, Some(Path::new("/tmp/DiskPilot"))).unwrap();
            assert!(s.connected && s.outdated);

            disconnect(input, claude::ID).unwrap();
            let doc: Value =
                serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            assert!(doc["mcpServers"].get("diskpilot").is_none());
            assert_eq!(doc["mcpServers"]["gh"]["command"], "npx");
        });
    }

    #[test]
    fn cursor_config_is_created_when_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        with_ctx(home, |input| {
            assert!(!status(input.ctx, cursor::ID, None).unwrap().connected);
            connect(input, cursor::ID, Path::new(EXE)).unwrap();
            let file = home.join(".cursor/mcp.json");
            let doc: Value =
                serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            assert_eq!(
                doc["mcpServers"]["diskpilot"],
                json!({"command": EXE, "args": ["mcp"]})
            );
            assert!(doc["mcpServers"]["diskpilot"].get("type").is_none());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600);
            }
        });
    }

    #[test]
    fn codex_gets_a_toml_table_and_keeps_comments() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let file = home.join(".codex/config.toml");
        write(
            &file,
            "# mine\nmodel = \"o3\"\n\n[mcp_servers.docs]\ncommand = \"npx\"\n",
        );
        with_ctx(home, |input| {
            connect(input, codex::ID, Path::new(EXE)).unwrap();
            let text = std::fs::read_to_string(&file).unwrap();
            assert!(text.starts_with("# mine\n"), "{text}");
            assert!(text.contains("[mcp_servers.diskpilot]"), "{text}");
            assert!(text.contains("args = [\"mcp\"]"), "{text}");
            assert!(
                status(input.ctx, codex::ID, Some(Path::new(EXE)))
                    .unwrap()
                    .connected
            );
            disconnect(input, codex::ID).unwrap();
            let text = std::fs::read_to_string(&file).unwrap();
            assert!(!text.contains("diskpilot"), "{text}");
            assert!(text.contains("[mcp_servers.docs]"), "{text}");
        });
    }

    #[test]
    fn someone_elses_diskpilot_entry_is_left_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let file = home.join(".gemini/config/mcp_config.json");
        let before = r#"{"mcpServers":{"diskpilot":{"command":"npx","args":["-y","other"]}}}"#;
        write(&file, before);
        with_ctx(home, |input| {
            assert!(connect(input, antigravity::ID, Path::new(EXE)).is_err());
            assert!(!status(input.ctx, antigravity::ID, None).unwrap().connected);
            disconnect(input, antigravity::ID).unwrap();
            assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
        });
    }
}
