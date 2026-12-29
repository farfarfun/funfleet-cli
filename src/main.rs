mod service;
use funfleet_api::Console;
use std::{env, io::Read, path::PathBuf};

const USAGE: &str = "funfleet hub [--relay|--no-relay]
  FUNFLEET_PORT selects the loopback port (default 7310). Set FUNFLEET_URL on clients to match.
funfleet runner start|start-sync <workspace>
funfleet runner team <workspace> (Linux, one dedicated resource and offline Codex image)
funfleet runner start|start-sync --workspace-root <path> [--workspace-root <path> ...]
funfleet runner status|list|stop|logs
funfleet runner stop-session <session-id>
funfleet doctor
funfleet doctor inline-media (check current task link publishing)
funfleet auth status (local configuration only, no network request)
funfleet auth login|logout (Windows Credential Manager or private Unix plaintext file)
funfleet codex [--dir ALIAS] [--model ID] [--effort LEVEL] [[--prompt TEXT] --json]
funfleet codex resume <native-uuid>|--last [--all] [[--prompt TEXT] --json]
funfleet codex --json returns sessionId, --prompt TEXT --json queues a turn and returns id and thread. Start and resume require a terminal without --json.
funfleet codex write request <thread> <path> --model <id> [--id <uuid>] (read the instruction from stdin, save and review the task JSON)
funfleet codex write approve <id> --confirm (read the original reviewed request JSON from stdin)
funfleet codex write list <thread>
funfleet codex write get|diff <id>
funfleet codex write stop|keep|discard <id> <generation>
funfleet resume [session] (without a terminal, lists sessions and exits 1)
funfleet resume --json (list local sessions as JSON lines)
funfleet terminal <session> --share-tmux <pane-id> [--color] [--allow-input] (Unix, read-only by default; input allows commands for 15 minutes)
funfleet terminal <session> --new-tmux --allow-input (Unix, create /bin/sh in current directory)
funfleet import <codex|claude|pi> <default-workspace> <transcript.jsonl> [--include-images] [--include-tools]
funfleet import <codex|claude|pi> --workspace <alias> <transcript.jsonl> [--include-images] [--include-tools]
funfleet import opencode <default-workspace|--workspace alias> <opencode.db> --session <ses_id> [--include-tools]
funfleet mcp
funfleet set-mode <session-id-or-prefix> default|plan (idle Claude or OpenCode sessions)
funfleet link-pr <url|owner/repo#N> (inside a running task)
funfleet display-links [self] <http(s)-url> [title] (inside a running task)
funfleet attach --socket <absolute-path> --list (Unix)
funfleet attach <native-thread-id> --socket <absolute-path> [--new-view] (Unix, share completed text with Hub until Ctrl+C)
funfleet detach <session-id> (Unix)
funfleet job list <session>
funfleet job attach <session> <key> --pid <pid> --label <label> --progress unknown|fraction|until (Linux, macOS, Windows)
funfleet job set|update|clear <session> <key> [options]
funfleet job run <session> <key> --label <label> --progress unknown|fraction|until [--wake-on-terminal] [--detach [--detach-log <new-file>]] -- <command> [args...]
funfleet usage [--since 24h] [--until TIME] [--json] (30m, 7d, ISO date or epoch ms, up to 31 days)
funfleet ping-peer --list [--all]
funfleet ping-peer <session> [--wake] <message> [--delivery-mode auto|queue|steer] [--receipt hub|caller]
funfleet search-peers [--limit N] [--] <query>
funfleet inspect-peer <session> [--limit N]
funfleet spawn-peer --name <title> <message> [--receipt hub|caller] (inside an authorized task)
funfleet spawn-peer --machine <machine> [--agent <agent>] --name <title> [--parent <session>] [--dir <workspace-alias>] [--model ID] [--effort low|medium|high] [--session-type simple|worktree] [--permission-mode default|plan] [--wait SECONDS] <message>
Use --message-file <path|-> instead of <message> to read a file or stdin.";

type Error = Box<dyn std::error::Error>;

fn message(value: Option<&str>, file: Option<&str>) -> Result<String, Error> {
    let mut text = String::new();
    match (value, file) {
        (Some(value), None) => text.push_str(value),
        (None, Some(path)) => {
            let input: Box<dyn Read> = if path == "-" {
                Box::new(std::io::stdin())
            } else {
                Box::new(std::fs::File::open(path)?)
            };
            input.take(16385).read_to_string(&mut text)?;
        }
        _ => return Err(USAGE.into()),
    }
    if text.trim().is_empty() || text.len() > 16384 {
        return Err("message must contain 1 to 16384 bytes".into());
    }
    Ok(text)
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    let args: Vec<_> = env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    match run(&args).await {
        Err(error)
            if matches!(
                args.first().copied(),
                Some(
                    "codex"
                        | "set-mode"
                        | "inspect-peer"
                        | "ping-peer"
                        | "search-peers"
                        | "spawn-peer"
                )
            ) =>
        {
            eprintln!("funfleet {}: {error}", args[0]);
            std::process::exit(if matches!(args[0], "spawn-peer" | "codex") {
                Console::spawn_exit_code(error.as_ref())
            } else {
                Console::peer_exit_code(error.as_ref())
            });
        }
        result => result,
    }
}

fn command_help(command: &str) {
    for line in USAGE
        .lines()
        .filter(|line| line.split_whitespace().nth(1) == Some(command))
    {
        println!("{line}");
    }
}

fn workspace(path: impl AsRef<std::path::Path>) -> Result<PathBuf, Error> {
    let path = path.as_ref().canonicalize()?;
    if !path.is_dir() {
        return Err("workspace must be a directory".into());
    }
    Ok(path)
}

fn runner_paths(args: &[&str]) -> Result<(PathBuf, Option<Vec<PathBuf>>), Error> {
    if let [path] = args
        && !path.starts_with("--")
    {
        return Ok((workspace(*path)?, None));
    }
    let mut roots = Vec::new();
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        let value = if arg == "--workspace-root" {
            args.next().filter(|v| !v.starts_with("--"))
        } else {
            arg.strip_prefix("--workspace-root=")
        };
        let raw = value
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or("--workspace-root requires a path")?;
        let path = if raw == "~" || raw.starts_with("~/") {
            let mut home = env::home_dir().ok_or("home directory unavailable")?;
            home.push(raw.trim_start_matches('~').trim_start_matches('/'));
            workspace(home)?
        } else {
            workspace(raw)?
        };
        if !roots.contains(&path) {
            if roots.len() == 64 {
                return Err("too many workspace roots".into());
            }
            roots.push(path);
        }
    }
    if roots.is_empty() {
        return Err("provide 1 to 64 workspace roots".into());
    }
    Ok((roots.remove(0), Some(roots)))
}

async fn codex_write(args: &[&str]) -> Result<(), Error> {
    let console = Console::connect()?;
    let usage = "see funfleet codex write --help";
    let result = match args {
        ["request", thread, path, "--model", model, rest @ ..]
            if !model.starts_with('-') && !model.trim().is_empty() =>
        {
            let id = match rest {
                [] => None,
                ["--id", id] => Some(*id),
                _ => return Err(usage.into()),
            };
            let prompt = message(None, Some("-"))?;
            console
                .request_write(thread, path, model, &prompt, id)
                .await?
        }
        ["approve", id, "--confirm"] => {
            // A JSON-escaped instruction can take six times its original byte count.
            let mut reviewed = String::new();
            std::io::stdin()
                .take(131073)
                .read_to_string(&mut reviewed)?;
            if reviewed.len() > 131072 {
                return Err("write request JSON exceeds 128 KiB".into());
            }
            console.approve_write(id, &reviewed).await?
        }
        [action @ ("list" | "get" | "diff"), id] => console.inspect_write(action, id).await?,
        [action @ ("stop" | "keep" | "discard"), id, generation] => {
            console
                .change_write(action, id, generation.parse()?)
                .await?
        }
        _ => return Err(usage.into()),
    };
    println!("{result}");
    Ok(())
}

async fn codex(args: &[&str]) -> Result<(), Error> {
    use std::io::IsTerminal;
    let (args, json) = match args {
        [args @ .., "--json"] => (args, true),
        _ if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() => (args, false),
        _ => return Err("use --json outside a terminal".into()),
    };
    let (args, prompt) = match args {
        [args @ .., "--prompt", text] if json => (args, Some(message(Some(text), None)?)),
        _ => (args, None),
    };
    let console = Console::connect()?;
    let id = match args {
        ["resume", "--last"] => console.resolve_codex(None, false).await?,
        ["resume", "--last", "--all"] => console.resolve_codex(None, true).await?,
        ["resume", native] => console.resolve_codex(Some(native), false).await?,
        _ => {
            let (mut directory, mut model, mut effort) = (None, None, None);
            let mut options = args.iter().copied();
            while let Some(flag) = options.next() {
                let slot = match flag {
                    "--dir" => &mut directory,
                    "--model" => &mut model,
                    "--effort" => &mut effort,
                    _ => return Err("unexpected option, see funfleet codex --help".into()),
                };
                let value = options
                    .next()
                    .filter(|s| !s.starts_with('-') && !s.trim().is_empty())
                    .ok_or("missing option value")?;
                if slot.replace(value).is_some() {
                    return Err("duplicate codex option".into());
                }
            }
            console
                .start_codex(directory.unwrap_or("default"), model, effort)
                .await?
        }
    };
    if let Some(text) = prompt {
        println!("{}", console.submit_codex(&id, &text).await?);
    } else if json {
        println!(r#"{{"sessionId":"{id}"}}"#);
    } else {
        eprintln!("Codex session {id}");
        console.resume(Some(&id)).await?;
    }
    Ok(())
}

async fn run(args: &[&str]) -> Result<(), Error> {
    match args {
        ["set-mode", "--help" | "-h"] => println!(
            "Usage: funfleet set-mode <session-id-or-prefix> default|plan (idle Claude or OpenCode sessions)"
        ),
        ["set-mode", id, mode] => {
            let session = Console::connect()?.set_mode(id, mode).await?;
            println!("funfleet set-mode: OK - {session} is now {mode} (applies on next resume)");
        }
        ["set-mode", ..] => {
            return Err("Usage: funfleet set-mode <session-id-or-prefix> default|plan".into());
        }
        ["auth"] | ["auth", "help" | "--help" | "-h"] => command_help("auth"),
        ["auth", "status"] => println!("{}", funfleet_api::auth_status()?),
        #[cfg(any(unix, windows))]
        ["auth", "login"] => funfleet_api::auth_login()?,
        #[cfg(any(unix, windows))]
        ["auth", "logout"] => funfleet_api::auth_logout()?,
        ["auth", ..] => return Err("Usage: funfleet auth status|login|logout".into()),
        [cmd @ ("connect" | "notify"), ..] => {
            eprintln!("The {cmd} command is unavailable in direct-connect mode.");
            std::process::exit(1)
        }
        ["display-links", "--help" | "-h"] => command_help("display-links"),
        ["display-links", args @ ..] => {
            let args = args.strip_prefix(&["self"]).unwrap_or(args);
            let [url, rest @ ..] = args else {
                return Err("missing link".into());
            };
            if rest.len() > 1
                || !url.trim().split_once("://").is_some_and(|(s, _)| {
                    s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https")
                })
                || env::var_os("FUNFLEET_PEER_TOKEN").is_none()
            {
                return Err("expected an HTTP(S) link in the current running task".into());
            }
            Console::connect()?
                .display_link(url.trim(), rest.first().copied())
                .await?;
            println!("Link added to current session");
        }
        ["link-pr", "--help" | "-h"] => println!("Usage: funfleet link-pr <url|owner/repo#N>"),
        ["link-pr", rest @ ..] => {
            let parsed = match rest {
                [input] if env::var_os("FUNFLEET_PEER_TOKEN").is_some() => {
                    funfleet_api::github_pr(input)
                }
                _ => None,
            };
            let Some((repo, number)) = parsed else {
                eprintln!("Usage: funfleet link-pr <url|owner/repo#N> inside a running task");
                std::process::exit(2)
            };
            let id = Console::connect()?
                .link_pr(&format!("{repo}#{number}"))
                .await?;
            println!("Linked {repo}#{number} to session {id}");
        }

        [cmd @ ("attach" | "detach"), "--help" | "-h"] => command_help(cmd),
        #[cfg(unix)]
        ["attach", "--socket", path, "--list"] | ["attach", "--list", "--socket", path] => {
            println!(
                "{}",
                funfleet_api::desktop_threads(std::path::Path::new(
                    path.strip_prefix("unix://").unwrap_or(path)
                ))
                .await?
            )
        }
        #[cfg(unix)]
        ["detach", id] => funfleet_api::detach_desktop(id)?,
        #[cfg(unix)]
        ["attach", id, "--socket", path]
        | ["attach", "--socket", path, id]
        | ["attach", id, "--socket", path, "--new-view"]
        | ["attach", "--socket", path, id, "--new-view"] => {
            funfleet_api::attach_desktop(
                std::path::Path::new(path.strip_prefix("unix://").unwrap_or(path)),
                id,
                args.contains(&"--new-view"),
            )
            .await?;
        }
        #[cfg(unix)]
        ["terminal", id, "--new-tmux", "--allow-input"] => {
            Console::connect()?.new_terminal(id).await?
        }
        #[cfg(unix)]
        ["terminal", id, "--share-tmux", pane, "--allow-input"]
        | [
            "terminal",
            id,
            "--share-tmux",
            pane,
            "--allow-input",
            "--color",
        ]
        | [
            "terminal",
            id,
            "--share-tmux",
            pane,
            "--color",
            "--allow-input",
        ] => {
            Console::connect()?
                .share_terminal(id, pane, args.contains(&"--color"), true)
                .await?
        }
        #[cfg(unix)]
        ["terminal", id, "--share-tmux", pane, "--color"] => {
            Console::connect()?
                .share_pane_options(id, pane, true)
                .await?
        }
        #[cfg(unix)]
        ["terminal", id, "--share-tmux", pane] => Console::connect()?.share_pane(id, pane).await?,
        [
            cmd @ ("codex" | "runner" | "doctor" | "terminal" | "import" | "hub" | "mcp" | "job"
            | "resume"),
            "--help" | "-h",
        ] => command_help(cmd),
        ["codex", "write", "--help" | "-h"] => command_help("codex"),
        ["codex", "write", rest @ ..] => codex_write(rest).await?,
        ["codex", rest @ ..] => codex(rest).await?,
        ["resume", "--json"] => Console::connect()?.list_local_sessions_json().await?,
        ["resume", id] if id.starts_with('-') => {
            return Err("unexpected resume flag; see funfleet resume --help".into());
        }
        ["resume"] => Console::connect()?.resume(None).await?,
        ["resume", id] => Console::connect()?.resume(Some(id)).await?,
        ["--help"] | ["-h"] => println!("{USAGE}"),
        ["--version"] | ["-v"] => println!("{}", env!("CARGO_PKG_VERSION")),
        ["usage", "--help" | "-h"] => println!("{USAGE}"),
        ["usage", rest @ ..] => {
            let fail = |(code, error): (i32, Error)| -> ! {
                eprintln!("funfleet usage: {error}");
                std::process::exit(code)
            };
            let mut since = None;
            let mut until = None;
            let mut json = false;
            let mut args = rest.iter().copied();
            while let Some(arg) = args.next() {
                match arg {
                    "--since" => since = Some(args.next().unwrap_or("")),
                    "--until" => until = Some(args.next().unwrap_or("")),
                    "--json" => json = true,
                    _ if arg.starts_with("--since=") => since = Some(&arg[8..]),
                    _ if arg.starts_with("--until=") => until = Some(&arg[8..]),
                    _ => fail((2, USAGE.into())),
                }
            }
            let window = Console::activity_window(since, until).unwrap_or_else(|e| fail((2, e)));
            let console = Console::connect()
                .unwrap_or_else(|e| fail((if e.is::<env::VarError>() { 3 } else { 2 }, e)));
            println!(
                "{}",
                console
                    .activity(window, json)
                    .await
                    .unwrap_or_else(|e| fail(e))
            );
        }
        ["mcp"] => funfleet_api::mcp().await?,
        ["hub", flags @ ..] if flags.iter().all(|s| matches!(*s, "--relay" | "--no-relay")) => {
            funfleet_api::hub_with_relay(flags.last() == Some(&"--relay")).await?;
        }
        ["job", "list", thread] => println!("{}", Console::connect()?.list_jobs(thread).await?),
        [
            "job",
            action @ ("set" | "update" | "clear"),
            thread,
            key,
            args @ ..,
        ] => println!(
            "{}",
            Console::connect()?
                .change_job(action, thread, key, args)
                .await?
        ),
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        ["job", "attach", thread, key, rest @ ..] => {
            let mut flags = rest.iter().copied();
            let mut pid = None;
            let mut options = Vec::new();
            while let Some(flag) = flags.next() {
                match flag {
                    "--pid" if pid.is_none() => pid = Some(flags.next().ok_or(USAGE)?.parse()?),
                    "--wake-on-terminal" => options.push(flag),
                    _ => options.extend([flag, flags.next().ok_or(USAGE)?]),
                }
            }
            Console::connect()?
                .attach_job(thread, key, pid.ok_or(USAGE)?, &options)
                .await?;
        }
        ["job", mode @ ("run" | "supervise"), thread, key, rest @ ..] => {
            let sep = rest.iter().position(|v| *v == "--").ok_or(USAGE)?;
            let command = &rest[sep + 1..];
            if command.is_empty() {
                return Err(USAGE.into());
            }
            let mut options = Vec::new();
            let mut flags = rest[..sep].iter().copied();
            let mut detach = false;
            let mut log = None;
            while let Some(flag) = flags.next() {
                match flag {
                    "--detach" if !detach && *mode == "run" => detach = true,
                    "--detach-log" if log.is_none() => log = Some(flags.next().ok_or(USAGE)?),
                    "--detach" | "--detach-log" => return Err(USAGE.into()),
                    "--wake-on-terminal" => options.push(flag),
                    _ => options.extend([flag, flags.next().ok_or(USAGE)?]),
                }
            }
            if detach {
                service::detach(thread, key, &options, command, log)?;
            } else {
                if log.is_some() {
                    return Err(USAGE.into());
                }
                Console::connect()?
                    .supervise_job(thread, key, &options, command, *mode == "supervise")
                    .await?;
            }
        }
        ["import", agent, "--workspace", alias, file, flags @ ..] => println!(
            "{}",
            funfleet_api::import_options(agent, alias, std::path::Path::new(file), true, flags)
                .await?
        ),
        ["import", agent, root, file, flags @ ..] if *root != "--workspace" => println!(
            "{}",
            funfleet_api::import_options(agent, root, std::path::Path::new(file), false, flags)
                .await?
        ),
        ["doctor", "inline-media"] => {
            println!("Inline images and video: unavailable through this bridge");
            if env::var_os("FUNFLEET_PEER_TOKEN").is_none() {
                return Err("display-links requires a running task credential".into());
            }
            let remaining = Console::connect()?
                .inline_media_status()
                .await
                .map_err(|_| "display-links credential rejected or Hub unavailable")?;
            println!("Display-links: authorized, {remaining} new links remaining");
            if remaining == 0 {
                return Err("link capacity reached; existing links can still be updated".into());
            }
        }
        ["doctor"] => println!("{}", funfleet_api::doctor().await?),
        ["runner", "team", "--help" | "-h"] => command_help("runner"),
        #[cfg(target_os = "linux")]
        ["runner", "team", root] => funfleet_api::team_runner(std::path::Path::new(root)).await?,
        ["runner", action @ ("status" | "list")] => println!(
            "{}",
            funfleet_api::runner_control(None, *action == "list").await?
        ),
        ["runner", "stop-session", id] => {
            println!("{}", funfleet_api::runner_control(Some(id), false).await?)
        }
        ["runner", "stop"] => service::control(None)?,
        ["runner", "logs"] => service::logs()?,
        [
            "runner",
            mode @ ("start" | "start-sync" | "serve"),
            args @ ..,
        ] => {
            let (root, extra) = runner_paths(args)?;
            match *mode {
                "start" => service::control(Some((root, extra)))?,
                "serve" => service::serve(root, extra).await?,
                _ => funfleet_api::runner_with_roots(root, extra, None).await?,
            }
        }
        [
            "ping-peer" | "inspect-peer" | "search-peers" | "spawn-peer",
            "--help" | "-h",
        ] => {
            command_help(args[0]);
        }
        ["ping-peer", "--list"]
        | ["ping-peer", "--list", "--all"]
        | ["ping-peer", "--all", "--list"] => {
            println!("{}", Console::connect()?.list("", args.len() == 2).await?)
        }
        [command @ ("search-peers" | "inspect-peer"), rest @ ..] => {
            let mut words = Vec::new();
            let mut limit = None;
            let mut args = rest.iter().copied();
            while let Some(arg) = args.next() {
                if arg == "--" && *command == "search-peers" {
                    words.extend(args);
                    break;
                }
                if matches!(arg, "--help" | "-h") {
                    command_help(command);
                    return Ok(());
                }
                if arg == "--limit" || arg.starts_with("--limit=") {
                    if limit.is_some() {
                        return Err(USAGE.into());
                    }
                    let value = arg
                        .strip_prefix("--limit=")
                        .or_else(|| args.next())
                        .ok_or(USAGE)?;
                    limit = Some(value.parse()?);
                } else if arg.starts_with('-') {
                    return Err(USAGE.into());
                } else {
                    words.push(arg);
                }
            }
            let limit = limit.unwrap_or(30);
            let query = words.join(" ");
            if query.trim().is_empty() || (*command == "inspect-peer" && words.len() != 1) {
                return Err(USAGE.into());
            }
            let console = Console::connect()?;
            let result = if *command == "inspect-peer" {
                console.inspect_limit(&query, limit).await?
            } else {
                console.list_limit(&query, false, limit).await?
            };
            println!("{result}");
        }
        ["ping-peer", rest @ ..] => {
            let (mut wake, mut receipt, mut mode) = (false, None, None);
            let (mut id, mut file, mut text) = (None, None, None);
            let mut args = rest.iter().copied();
            while let Some(arg) = args.next() {
                if !arg.starts_with('-') {
                    if id.is_none() {
                        id = Some(arg);
                    } else if text.replace(arg).is_some() {
                        return Err(USAGE.into());
                    }
                    continue;
                }
                if arg == "--wake" && !wake {
                    wake = true;
                    continue;
                }
                if matches!(arg, "--help" | "-h") {
                    command_help("ping-peer");
                    return Ok(());
                }
                let (flag, inline) = arg
                    .split_once('=')
                    .map_or((arg, None), |(k, v)| (k, Some(v)));
                let value = inline
                    .or_else(|| args.next())
                    .filter(|s| !s.is_empty())
                    .ok_or(USAGE)?;
                match flag {
                    "--delivery-mode"
                        if mode.is_none() && matches!(value, "auto" | "queue" | "steer") =>
                    {
                        mode = Some(value)
                    }
                    "--receipt" if receipt.is_none() && matches!(value, "hub" | "caller") => {
                        receipt = Some(value)
                    }
                    "--message-file" if file.is_none() => file = Some(value),
                    _ => return Err(USAGE.into()),
                }
            }
            let id = id.ok_or(USAGE)?;
            let prompt = message(text, file)?;
            let result = Console::connect()?
                .deliver_receipt(id, &prompt, wake, mode.unwrap_or("auto"), receipt)
                .await?;
            println!("{result}");
        }
        ["spawn-peer", args @ ..] => {
            let (mut machine, mut receipt, mut file, mut text) = (None, None, None, None);
            let mut options = funfleet_api::SpawnOptions::default();
            let mut wait = None;
            let mut title = None;
            let mut args = args.iter().copied();
            let mut seen = std::collections::HashSet::new();
            while let Some(arg) = args.next() {
                if matches!(arg, "--help" | "-h") {
                    command_help("spawn-peer");
                    return Ok(());
                }
                if arg == "--" || !arg.starts_with('-') {
                    let literal = if arg == "--" {
                        let last = args.next().ok_or(USAGE)?;
                        if args.next().is_some() {
                            return Err(USAGE.into());
                        }
                        last
                    } else {
                        arg
                    };
                    if text.replace(literal).is_some() {
                        return Err(USAGE.into());
                    }
                    continue;
                }
                let (flag, inline) = arg
                    .split_once('=')
                    .map_or((arg, None), |(k, v)| (k, Some(v)));
                if !seen.insert(flag) {
                    return Err(USAGE.into());
                }
                let value = inline
                    .or_else(|| args.next())
                    .filter(|s| !s.is_empty())
                    .ok_or(USAGE)?;
                match flag {
                    "--machine" => machine = Some(value),
                    "--wait" => wait = Some(value),
                    "--permission-mode" if matches!(value, "default" | "plan") => {
                        options.permission_mode = Some(value)
                    }
                    "--receipt" if matches!(value, "caller" | "hub") => receipt = Some(value),
                    "--agent" => options.agent = Some(value),
                    "--name" => title = Some(value),
                    "--parent" => options.parent = Some(value),
                    "--dir" => options.workspace = Some(value),
                    "--model" => options.model = Some(value),
                    "--effort" => options.effort = Some(value),
                    "--session-type" => {
                        options.worktree = match value {
                            "simple" => false,
                            "worktree" => true,
                            _ => return Err(USAGE.into()),
                        }
                    }
                    "--message-file" => file = Some(value),
                    _ => return Err(USAGE.into()),
                }
            }
            let title = title.ok_or(USAGE)?;
            let result = match machine {
                Some(machine) if receipt.is_none() => {
                    let env_wait = std::env::var("HAPI_WAIT_ACTIVE_SECS").ok();
                    if let Some(value) = wait.or(env_wait.as_deref().filter(|v| !v.is_empty())) {
                        let duration = std::time::Duration::try_from_secs_f64(
                            value.parse().map_err(|_| USAGE)?,
                        )
                        .map_err(|_| USAGE)?;
                        if duration.is_zero() {
                            return Err(USAGE.into());
                        }
                        options.wait = Some(duration);
                    }
                    Console::connect()?
                        .spawn_with_options(machine, title, &message(text, file)?, options)
                        .await?
                }
                None if seen
                    .iter()
                    .all(|k| matches!(*k, "--name" | "--receipt" | "--message-file")) =>
                {
                    Console::connect()?
                        .spawn_receipt(title, &message(text, file)?, receipt)
                        .await?
                }
                _ => return Err(USAGE.into()),
            };
            println!("{result}");
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
