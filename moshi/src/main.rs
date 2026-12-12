use std::env;
use std::process::{Command, ExitCode};

const BIN_ENV: &str = "MOSHI_OPENCODE_BIN";
const DEFAULT_BIN: &str = "opencode";

const HELP: &str = "\
moshi - OpenCode Pocket-AI wrapper

USAGE:
  moshi                          auto mode: pick the agent from the prompt
  moshi <prompt...>              run a prompt with the default agent
  moshi run <prompt...> [--agent <id>] [--model <provider/model>] [--auto] [--json]
  moshi review [target]          read-only review with the reviewer agent
  moshi audit [target]           security audit with the security-auditor agent
  moshi owner <question...>      consult the owner-ceo profile
  moshi auto <prompt...>         pick the agent automatically from keywords
  moshi models                   list OpenCode models
  moshi sessions                 list sessions
  moshi status                   background service status

ENV:
  MOSHI_OPENCODE_BIN             opencode binary (default: opencode)
";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => cmd_auto(&[]),
        Some("help") | Some("--help") | Some("-h") => {
            print!("{HELP}");
            ExitCode::SUCCESS
        }
        Some("run") => cmd_run(&args[1..]),
        Some("review") => cmd_agent("reviewer", "Review", &args[1..]),
        Some("audit") => cmd_agent("security-auditor", "Audit", &args[1..]),
        Some("owner") => cmd_agent("owner-ceo", "Advise on", &args[1..]),
        Some("auto") => cmd_auto(&args[1..]),
        Some("models") => passthrough(&["models"]),
        Some("status") => passthrough(&["service", "status"]),
        Some("sessions") => passthrough(&["session", "list"]),
        Some(other) => {
            // Anything unknown is treated as a prompt for `run`.
            let mut rest = vec![other.to_string()];
            rest.extend_from_slice(&args[1..]);
            cmd_run(&rest)
        }
    }
}

fn opencode() -> Command {
    let bin = env::var(BIN_ENV).unwrap_or_else(|_| DEFAULT_BIN.to_string());
    Command::new(bin)
}

fn exec(mut cmd: Command) -> ExitCode {
    match cmd.status() {
        Ok(status) => ExitCode::from(status.code().unwrap_or(1) as u8),
        Err(err) => {
            eprintln!("moshi: gagal menjalankan opencode: {err}");
            eprintln!("moshi: pastikan `opencode` ada di PATH, atau set {BIN_ENV}.");
            ExitCode::from(127)
        }
    }
}

fn passthrough(args: &[&str]) -> ExitCode {
    let mut cmd = opencode();
    cmd.args(args);
    exec(cmd)
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("moshi: {message}");
    ExitCode::from(2)
}

fn cmd_run(args: &[String]) -> ExitCode {
    let mut cmd = opencode();
    cmd.arg("run");
    let mut prompt: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--agent" | "-a" => {
                i += 1;
                match args.get(i) {
                    Some(value) => {
                        cmd.arg("--agent").arg(value);
                    }
                    None => return usage_error("--agent butuh nilai"),
                }
            }
            "--model" | "-m" => {
                i += 1;
                match args.get(i) {
                    Some(value) => {
                        cmd.arg("--model").arg(value);
                    }
                    None => return usage_error("--model butuh nilai"),
                }
            }
            "--auto" => {
                cmd.arg("--auto");
            }
            "--json" => {
                cmd.arg("--format").arg("json");
            }
            "--continue" | "-c" => {
                cmd.arg("--continue");
            }
            other => prompt.push(other),
        }
        i += 1;
    }
    if prompt.is_empty() {
        return usage_error("prompt kosong. Contoh: moshi run \"jelaskan repo ini\"");
    }
    cmd.arg(prompt.join(" "));
    exec(cmd)
}

fn cmd_agent(agent: &str, verb: &str, args: &[String]) -> ExitCode {
    let target = if args.is_empty() {
        "the current project".to_string()
    } else {
        args.join(" ")
    };
    let prompt =
        format!("{verb} {target}. Report findings in severity order with file and line references.");
    let mut cmd = opencode();
    cmd.arg("run").arg("--agent").arg(agent).arg(prompt);
    exec(cmd)
}

fn cmd_auto(args: &[String]) -> ExitCode {
    let prompt = args.join(" ");
    let lower = prompt.to_lowercase();
    let agent = if ["audit", "security", "secret", "malware", "firewall"]
        .iter()
        .any(|keyword| lower.contains(keyword))
    {
        "security-auditor"
    } else if ["review", "bug", "test", "diff"]
        .iter()
        .any(|keyword| lower.contains(keyword))
    {
        "reviewer"
    } else {
        "build"
    };
    let prompt = if prompt.is_empty() {
        "Inspect the current project and suggest the next best step.".to_string()
    } else {
        prompt
    };
    let mut cmd = opencode();
    cmd.arg("run")
        .arg("--auto")
        .arg("--agent")
        .arg(agent)
        .arg(prompt);
    exec(cmd)
}
