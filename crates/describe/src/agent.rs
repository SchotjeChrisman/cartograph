//! Mapping agents: an agent CLI that reads the code with read-only tools and cartograph's own
//! MCP server, and reports what the session cost.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use graph::GraphDir;

use crate::backend::{BackendError, ProgramOutput, run_program};

/// The cartograph tools an agent may call, as MCP tool names.
const CARTOGRAPH_TOOLS: [&str; 3] = [
    "mcp__cartograph__overview",
    "mcp__cartograph__find",
    "mcp__cartograph__explore",
];
const READ_TOOLS: &str = "Read,Glob,Grep";

/// One agent session's settings.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentCall<'a> {
    pub model: &'a str,
    /// The most the session may spend; the CLI stops it there.
    pub max_budget_usd: f64,
}

/// How a session ended. The cost counts even when no reply came.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentOutcome {
    pub cost_usd: f64,
    /// The final message, or why the session ended without one.
    pub reply: Result<String, String>,
}

/// Runs one prompt as an agent session.
pub trait Agent {
    fn run(&self, prompt: &str, call: &AgentCall) -> Result<AgentOutcome, BackendError>;
}

/// Which agent CLI drives the sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentKind {
    Claude,
    /// Flags not yet tried against a real codex. It reports no cost, so the run ceiling
    /// cannot stop it.
    Codex,
}

/// An agent CLI working in the project `root`, with `cartograph` (this executable) as its MCP
/// server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentCli {
    kind: AgentKind,
    root: PathBuf,
    cartograph: PathBuf,
}

impl AgentCli {
    pub fn claude(root: &Path, cartograph: &Path) -> Self {
        Self::new(AgentKind::Claude, root, cartograph)
    }

    pub fn codex(root: &Path, cartograph: &Path) -> Self {
        Self::new(AgentKind::Codex, root, cartograph)
    }

    fn new(kind: AgentKind, root: &Path, cartograph: &Path) -> Self {
        AgentCli {
            kind,
            root: root.to_path_buf(),
            cartograph: cartograph.to_path_buf(),
        }
    }

    /// The program and its arguments for one session; the prompt goes to stdin.
    pub fn command_line(&self, call: &AgentCall, last_message: &Path) -> (String, Vec<String>) {
        match self.kind {
            AgentKind::Claude => ("claude".to_string(), self.claude_arguments(call)),
            AgentKind::Codex => ("codex".to_string(), self.codex_arguments(last_message)),
        }
    }

    fn mcp_arguments(&self) -> Vec<String> {
        vec![
            "mcp".to_string(),
            "--root".to_string(),
            self.root.display().to_string(),
        ]
    }

    fn claude_arguments(&self, call: &AgentCall) -> Vec<String> {
        let mcp_config = serde_json::json!({
            "mcpServers": {
                "cartograph": {
                    "command": self.cartograph.display().to_string(),
                    "args": self.mcp_arguments(),
                }
            }
        });
        let allowed = format!("{READ_TOOLS},{}", CARTOGRAPH_TOOLS.join(","));
        [
            "-p",
            "--model",
            call.model,
            "--restricted",
            "--tools",
            READ_TOOLS,
            "--mcp-config",
            &mcp_config.to_string(),
            "--strict-mcp-config",
            "--allowedTools",
            &allowed,
            "--permission-prompts",
            "none",
            "--no-session-persistence",
            "--output-format",
            "json",
            "--max-budget-usd",
            &format!("{:.2}", call.max_budget_usd),
        ]
        .map(String::from)
        .to_vec()
    }

    fn codex_arguments(&self, last_message: &Path) -> Vec<String> {
        let server_args = serde_json::to_string(&self.mcp_arguments()).expect("strings serialize");
        let server_command = serde_json::to_string(&self.cartograph.display().to_string())
            .expect("strings serialize");
        [
            "exec",
            "-",
            "--sandbox",
            "read-only",
            "--skip-git-repo-check",
            "-C",
            &self.root.display().to_string(),
            "-c",
            &format!("mcp_servers.cartograph.command={server_command}"),
            "-c",
            &format!("mcp_servers.cartograph.args={server_args}"),
            "--output-last-message",
            &last_message.display().to_string(),
        ]
        .map(String::from)
        .to_vec()
    }
}

impl Agent for AgentCli {
    fn run(&self, prompt: &str, call: &AgentCall) -> Result<AgentOutcome, BackendError> {
        // Inside the project's own graph folder, not the shared temp folder, where another user
        // could plant a link at a predictable name.
        let last_message = GraphDir::of_root(&self.root).path().join(format!(
            "agent-{}-{:?}.txt",
            std::process::id(),
            std::thread::current().id()
        ));
        let (program, arguments) = self.command_line(call, &last_message);
        let output = run_program(&program, &arguments, Some(&self.root), prompt)?;
        match self.kind {
            AgentKind::Claude => parse_claude_result(&program, &output),
            AgentKind::Codex => {
                let message = std::fs::read_to_string(&last_message);
                let _ = std::fs::remove_file(&last_message);
                if !output.status.success() {
                    return Err(output.failure(&program));
                }
                Ok(AgentOutcome {
                    cost_usd: 0.0,
                    reply: Ok(message.map_err(BackendError::Io)?),
                })
            }
        }
    }
}

#[derive(Deserialize)]
struct ClaudeResult {
    #[serde(default)]
    subtype: String,
    #[serde(default)]
    is_error: bool,
    result: Option<String>,
    total_cost_usd: Option<f64>,
}

/// Reads `claude --output-format json`. The CLI can exit non-zero after a session that spent
/// money, so a result object on stdout wins over the exit status.
fn parse_claude_result(
    program: &str,
    output: &ProgramOutput,
) -> Result<AgentOutcome, BackendError> {
    let parsed: ClaudeResult =
        serde_json::from_slice(&output.stdout).map_err(|error| BackendError::Failed {
            program: program.to_string(),
            status: output.status.code(),
            stderr: format!(
                "no JSON result ({error}): {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        })?;
    let reply = match parsed.result {
        Some(text) if !parsed.is_error => Ok(text),
        text => Err(format!(
            "the session ended with {}{}",
            parsed.subtype,
            text.filter(|text| !text.is_empty())
                .map(|text| format!(": {text}"))
                .unwrap_or_default()
        )),
    };
    Ok(AgentOutcome {
        cost_usd: parsed.total_cost_usd.unwrap_or(0.0),
        reply,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CALL: AgentCall = AgentCall {
        model: "claude-sonnet-5-5",
        max_budget_usd: 1.5,
    };

    fn value_after<'a>(arguments: &'a [String], flag: &str) -> &'a str {
        let at = arguments
            .iter()
            .position(|argument| argument == flag)
            .unwrap_or_else(|| panic!("{flag} missing from {arguments:?}"));
        &arguments[at + 1]
    }

    #[test]
    fn claude_runs_restricted_with_read_tools_and_the_cartograph_server() {
        let agent = AgentCli::claude(Path::new("/repo"), Path::new("/bin/cartograph"));
        let (program, arguments) = agent.command_line(&CALL, Path::new("/unused"));

        assert_eq!(program, "claude");
        assert_eq!(arguments[0], "-p");
        assert_eq!(value_after(&arguments, "--model"), "claude-sonnet-5-5");
        assert_eq!(value_after(&arguments, "--max-budget-usd"), "1.50");
        assert_eq!(value_after(&arguments, "--tools"), "Read,Glob,Grep");
        assert_eq!(
            value_after(&arguments, "--allowedTools"),
            "Read,Glob,Grep,mcp__cartograph__overview,mcp__cartograph__find,mcp__cartograph__explore"
        );
        assert_eq!(value_after(&arguments, "--output-format"), "json");
        assert_eq!(value_after(&arguments, "--permission-prompts"), "none");
        for flag in [
            "--restricted",
            "--strict-mcp-config",
            "--no-session-persistence",
        ] {
            assert!(arguments.iter().any(|argument| argument == flag), "{flag}");
        }
        let config: serde_json::Value =
            serde_json::from_str(value_after(&arguments, "--mcp-config")).unwrap();
        assert_eq!(
            config,
            serde_json::json!({"mcpServers": {"cartograph": {
                "command": "/bin/cartograph", "args": ["mcp", "--root", "/repo"]
            }}})
        );
    }

    #[test]
    fn codex_runs_read_only_in_the_root_and_writes_its_last_message_to_a_file() {
        let agent = AgentCli::codex(Path::new("/repo"), Path::new("/bin/cartograph"));
        let (program, arguments) = agent.command_line(&CALL, Path::new("/tmp/last.txt"));

        assert_eq!(program, "codex");
        assert_eq!(&arguments[..2], ["exec", "-"]);
        assert_eq!(value_after(&arguments, "--sandbox"), "read-only");
        assert_eq!(value_after(&arguments, "-C"), "/repo");
        assert_eq!(
            value_after(&arguments, "--output-last-message"),
            "/tmp/last.txt"
        );
        assert!(
            arguments.contains(&r#"mcp_servers.cartograph.command="/bin/cartograph""#.to_string())
        );
        assert!(
            arguments
                .contains(&r#"mcp_servers.cartograph.args=["mcp","--root","/repo"]"#.to_string())
        );
    }

    fn output(code: i32, stdout: &[u8], stderr: &[u8]) -> ProgramOutput {
        use std::os::unix::process::ExitStatusExt;
        ProgramOutput {
            status: std::process::ExitStatus::from_raw(code << 8),
            stdout: stdout.to_vec(),
            stderr: stderr.to_vec(),
        }
    }

    #[test]
    fn a_finished_session_gives_its_reply_and_cost() {
        let stdout = br#"{"type":"result","subtype":"success","is_error":false,"result":"{\"systems\":[]}","total_cost_usd":0.42}"#;
        let outcome = parse_claude_result("claude", &output(0, stdout, b"")).unwrap();
        assert_eq!(
            outcome,
            AgentOutcome {
                cost_usd: 0.42,
                reply: Ok(r#"{"systems":[]}"#.to_string())
            }
        );
    }

    #[test]
    fn a_session_stopped_by_its_budget_still_counts_its_cost() {
        let stdout = br#"{"subtype":"error_max_budget_usd","is_error":true,"result":null,"total_cost_usd":1.51}"#;
        let outcome = parse_claude_result("claude", &output(1, stdout, b"")).unwrap();
        assert_eq!(outcome.cost_usd, 1.51);
        assert_eq!(
            outcome.reply,
            Err("the session ended with error_max_budget_usd".to_string())
        );
    }

    #[test]
    fn output_without_a_result_object_is_a_failure_with_stderr() {
        let error = parse_claude_result("claude", &output(2, b"", b"not logged in")).unwrap_err();
        assert!(error.to_string().contains("status 2"), "{error}");
        assert!(error.to_string().contains("not logged in"), "{error}");
    }
}
