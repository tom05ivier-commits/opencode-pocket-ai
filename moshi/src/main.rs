use std::env;
use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

const BIN_ENV: &str = "MOSHI_OPENCODE_BIN";
const DEFAULT_BIN: &str = "opencode";
const COPILOT_BIN_ENV: &str = "MOSHI_COPILOT_BIN";
const TMUX_BIN_ENV: &str = "MOSHI_TMUX_BIN";
const PROOT_BIN_ENV: &str = "MOSHI_PROOT_BIN";
const DOCKER_BIN_ENV: &str = "MOSHI_DOCKER_BIN";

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
  moshi copilot [args...]        run GitHub Copilot CLI
  moshi tmux [args...]           run tmux
  moshi proot [distro] [args...] run proot-distro
  moshi docker [args...]         run Docker
  moshi stack                    detect the integrated pocket stack

ENV:
  MOSHI_OPENCODE_BIN             opencode binary (default: opencode)
  MOSHI_COPILOT_BIN              Copilot CLI binary (default: copilot)
  MOSHI_TMUX_BIN                 tmux binary (default: tmux)
  MOSHI_PROOT_BIN                proot-distro binary (default: proot-distro)
  MOSHI_DOCKER_BIN               Docker binary (default: docker)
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
        Some("copilot") => cmd_passthrough(COPILOT_BIN_ENV, "copilot", "Copilot CLI", &args[1..]),
        Some("tmux") => cmd_passthrough(TMUX_BIN_ENV, "tmux", "tmux", &args[1..]),
        Some("proot") | Some("distro") => cmd_proot(&args[1..]),
        Some("docker") => cmd_passthrough(DOCKER_BIN_ENV, "docker", "Docker", &args[1..]),
        Some("stack") => cmd_stack(),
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

fn exec_named(mut cmd: Command, label: &str, bin_env: &str) -> ExitCode {
    match cmd.status() {
        Ok(status) => ExitCode::from(status.code().unwrap_or(1) as u8),
        Err(err) => {
            eprintln!("moshi: gagal menjalankan {label}: {err}");
            eprintln!("moshi: pastikan binary tersedia di PATH atau set {bin_env}.");
            ExitCode::from(127)
        }
    }
}

fn cmd_passthrough(env_name: &str, default_bin: &str, label: &str, args: &[String]) -> ExitCode {
    let bin = env::var(env_name).unwrap_or_else(|_| default_bin.to_string());
    let mut cmd = Command::new(&bin);
    cmd.args(args);
    exec_named(cmd, label, env_name)
}

fn cmd_proot(args: &[String]) -> ExitCode {
    if args.is_empty() {
        return cmd_passthrough(PROOT_BIN_ENV, "proot-distro", "proot-distro", args);
    }

    let passthrough_subcommands = [
        "login",
        "install",
        "remove",
        "reset",
        "backup",
        "restore",
        "rename",
        "list",
        "list-aliases",
        "clear-cache",
        "nethosts",
        "help",
        "search",
        "build",
        "run",
        "ps",
        "kill",
        "copy",
        "sync",
        "pull",
        "push",
        "termux",
        "update",
        "-h",
        "--help",
    ];
    if args[0] == "--" {
        return cmd_passthrough(PROOT_BIN_ENV, "proot-distro", "proot-distro", &args[1..]);
    }
    if passthrough_subcommands.contains(&args[0].as_str()) {
        return cmd_passthrough(PROOT_BIN_ENV, "proot-distro", "proot-distro", args);
    }

    let mut proot_args = vec!["login".to_string(), args[0].clone()];
    proot_args.extend_from_slice(&args[1..]);
    cmd_passthrough(PROOT_BIN_ENV, "proot-distro", "proot-distro", &proot_args)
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
    let prompt = format!(
        "{verb} {target}. Report findings in severity order with file and line references."
    );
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

fn path_has_binary(name: &str) -> bool {
    if name.contains('/') || name.contains('\\') {
        return path_is_resolvable(Path::new(name));
    }

    #[cfg(windows)]
    {
        let extensions: Vec<String> = env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string())
            .split(';')
            .map(|extension| extension.to_ascii_lowercase())
            .collect();

        return env::var_os("PATH").is_some_and(|path| {
            env::split_paths(&path).any(|directory| {
                let base = directory.join(name);
                path_is_executable(&base)
                    || extensions.iter().any(|extension| {
                        path_is_executable(&base.with_extension(extension.trim_start_matches('.')))
                    })
            })
        });
    }

    #[cfg(not(windows))]
    {
        env::var_os("PATH").is_some_and(|path| {
            env::split_paths(&path).any(|directory| path_is_executable(&directory.join(name)))
        })
    }
}

fn path_is_executable(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }

    #[cfg(unix)]
    {
        metadata.permissions().mode() & 0o111 != 0
    }

    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(windows)]
fn path_is_resolvable(path: &Path) -> bool {
    if path_is_executable(path) {
        return true;
    }

    if path.extension().is_some() {
        return false;
    }

    let extensions = env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string());
    extensions.split(';').any(|extension| {
        path_is_executable(&path.with_extension(extension.trim_start_matches('.')))
    })
}

#[cfg(not(windows))]
fn path_is_resolvable(path: &Path) -> bool {
    path_is_executable(path)
}

fn cmd_stack() -> ExitCode {
    let tools = [
        ("opencode", BIN_ENV, DEFAULT_BIN),
        ("Copilot CLI", COPILOT_BIN_ENV, "copilot"),
        ("tmux", TMUX_BIN_ENV, "tmux"),
        ("proot-distro", PROOT_BIN_ENV, "proot-distro"),
        ("Docker", DOCKER_BIN_ENV, "docker"),
    ];

    println!("OpenCode Pocket-AI stack:");
    for (label, env_name, default_bin) in tools {
        let bin = env::var(env_name).unwrap_or_else(|_| default_bin.to_string());
        let state = if path_has_binary(&bin) {
            "available"
        } else {
            "missing"
        };
        println!("  {label:<16} {state:<9} {bin}");
    }
    ExitCode::SUCCESS
}
