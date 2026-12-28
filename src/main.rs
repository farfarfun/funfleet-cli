mod service;
use funfleet_api::Console;
use std::{env, io::Read, path::PathBuf};

const USAGE: &str = "funfleet hub [--relay|--no-relay]
funfleet runner start|start-sync <workspace>
funfleet runner status|list|stop|logs
funfleet runner stop-session <session-id>
funfleet doctor
funfleet import <codex|claude|pi> <default-workspace> <transcript.jsonl>
funfleet mcp
funfleet job list <session>
funfleet job set|update|clear <session> <key> [options]
funfleet job run <session> <key> --label <label> --progress unknown -- <command> [args...]
funfleet usage [--since 24h] [--until epoch_ms] [--json]
funfleet ping-peer --list [--all]
funfleet ping-peer <session> [--wake] <message>
funfleet search-peers <query>
funfleet inspect-peer <session> [--limit N]
funfleet spawn-peer --name <title> <message> (inside an authorized task)
funfleet spawn-peer --machine <machine> [--agent <agent>] --name <title> [--parent <session>] <message>
Use --message-file <path|-> instead of <message> to read a file or stdin.";

type Error = Box<dyn std::error::Error>;

fn message(args: &[&str]) -> Result<String, Error> {
    let mut text = String::new();
    match args {
        [value] => text.push_str(value),
        ["--message-file", path] => {
            let input: Box<dyn Read> = if *path == "-" {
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
    match args.as_slice() {
        ["--help"] | ["-h"] => println!("{USAGE}"),
        ["usage", rest @ ..] => {
            let mut since = None;
            let mut until = None;
            let mut args = rest.iter().copied();
            while let Some(arg) = args.next() {
                match arg {
                    "--since" => since = Some(args.next().ok_or(USAGE)?),
                    "--until" => until = Some(args.next().ok_or(USAGE)?),
                    "--json" => {}
                    _ => return Err(USAGE.into()),
                }
            }
            println!("{}", Console::connect()?.usage(since, until).await?);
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
        [
            "job",
            "run",
            thread,
            key,
            "--label",
            label,
            "--progress",
            "unknown",
            "--",
            args @ ..,
        ] => {
            Console::connect()?
                .run_job(thread, key, label, args)
                .await?
        }
        ["import", agent, root, file] => println!(
            "{}",
            funfleet_api::import(
                agent,
                std::path::Path::new(root),
                std::path::Path::new(file)
            )
            .await?
        ),
        ["doctor"] => println!("{}", funfleet_api::doctor().await?),
        ["runner", action @ ("status" | "list")] => println!(
            "{}",
            funfleet_api::runner_control(None, *action == "list").await?
        ),
        ["runner", "stop-session", id] => {
            println!("{}", funfleet_api::runner_control(Some(id), false).await?)
        }
        ["runner", "stop"] => service::control(None)?,
        ["runner", "logs"] => service::logs()?,
        ["runner", mode @ ("start" | "start-sync" | "serve"), root] => {
            let root = PathBuf::from(root).canonicalize()?;
            if !root.is_dir() {
                return Err("workspace must be a directory".into());
            }
            match *mode {
                "start" => service::control(Some(root))?,
                "serve" => service::serve(root).await?,
                _ => funfleet_api::runner(root).await?,
            }
        }
        ["ping-peer", "--list"] | ["ping-peer", "--list", "--all"] => {
            println!("{}", Console::connect()?.list("", args.len() == 2).await?)
        }
        ["search-peers", query] => println!("{}", Console::connect()?.list(query, false).await?),
        ["inspect-peer", id, "--limit", n] => println!(
            "{}",
            Console::connect()?.inspect_limit(id, n.parse()?).await?
        ),
        ["inspect-peer", id] => println!("{}", Console::connect()?.inspect(id).await?),
        ["ping-peer", id, rest @ ..] if !id.starts_with('-') => {
            let wake = rest.first() == Some(&"--wake");
            let prompt = message(if wake { &rest[1..] } else { rest })?;
            match Console::connect()?.ping(id, &prompt, wake).await {
                Ok(result) => println!("{result}"),
                Err(e) if e.is::<funfleet_api::InactivePeer>() => {
                    eprintln!("{e}");
                    std::process::exit(5);
                }
                Err(e) => return Err(e),
            }
        }
        ["spawn-peer", "--name", title, rest @ ..] => println!(
            "{}",
            Console::connect()?
                .spawn_member(title, &message(rest)?)
                .await?
        ),
        ["spawn-peer", "--machine", machine, args @ ..] => {
            let (agent, title, rest) = match args {
                ["--agent", agent, "--name", title, rest @ ..] => (Some(*agent), title, rest),
                ["--name", title, rest @ ..] => (None, title, rest),
                _ => return Err(USAGE.into()),
            };
            let (parent, rest) = match rest {
                ["--parent", id, tail @ ..] => (Some(*id), tail),
                _ => (None, rest),
            };
            println!(
                "{}",
                Console::connect()?
                    .spawn(machine, agent, title, parent, &message(rest)?)
                    .await?
            );
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}
