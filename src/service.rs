use super::Error;
use std::{
    env,
    fs::TryLockError,
    fs::{self, File, OpenOptions},
    io::ErrorKind,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread::sleep,
    time::Duration,
};

fn state() -> Result<PathBuf, Error> {
    let dir = env::var_os("FUNFLEET_STATE_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .map(|home| PathBuf::from(home).join(".funfleet"))
        })
        .ok_or("set FUNFLEET_STATE_DIR")?;
    if !dir.is_absolute() {
        return Err("runner state directory must be absolute".into());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&dir)?;
    Ok(dir)
}
fn lock(path: &Path) -> Result<Option<File>, Error> {
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}
fn remove(path: &Path) -> Result<(), Error> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

pub fn control(start: Option<(PathBuf, Option<Vec<PathBuf>>)>) -> Result<(), Error> {
    let dir = state()?;
    let _control = lock(&dir.join("control.lock"))?.ok_or("runner control busy")?;
    let ready = dir.join("runner.ready");
    remove(&ready)?;
    let deadline = std::time::Instant::now() + Duration::from_secs(12);
    while lock(&dir.join("runner.lock"))?.is_none() {
        if std::time::Instant::now() > deadline {
            if start.is_none() {
                println!("runner draining active sessions");
                return Ok(());
            }
            return Err("runner still draining active sessions; retry after they finish".into());
        }
        sleep(Duration::from_millis(100));
    }
    let Some((root, extra)) = start else {
        println!("runner stopped");
        return Ok(());
    };
    let log = dir.join("runner.log");
    if log.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        return Err("invalid log path".into());
    }
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let output = options.open(&log)?;
    let mut cmd = Command::new(env::current_exe()?);
    cmd.args(["runner", "serve"]);
    if let Some(paths) = extra {
        for path in std::iter::once(root).chain(paths) {
            cmd.arg("--workspace-root").arg(path);
        }
    } else {
        cmd.arg(root);
    }
    cmd.stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(output);
    background(&mut cmd);
    let mut child = cmd.spawn()?;
    for _ in 0..750 {
        if child.try_wait()?.is_some() {
            return Err(format!("runner exited; see {}", log.display()).into());
        }
        if ready.is_file() {
            println!("runner started: {}", child.id());
            return Ok(());
        }
        sleep(Duration::from_millis(100));
    }
    child.kill()?;
    child.wait()?;
    Err("runner startup timed out".into())
}

pub async fn serve(root: PathBuf, extra: Option<Vec<PathBuf>>) -> Result<(), Error> {
    let dir = state()?;
    let _guard = lock(&dir.join("runner.lock"))?.ok_or("runner already running")?;
    funfleet_api::runner_control(None, false).await?;
    funfleet_api::runner_with_roots(root, extra, Some(dir.join("runner.ready"))).await
}

pub fn logs() -> Result<(), Error> {
    let path = state()?.join("runner.log");
    if !path.is_file() {
        return Err("no runner log".into());
    }
    println!("{}", path.display());
    Ok(())
}

fn background(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x00000008 | 0x00000200);
    }
}

pub fn detach(
    thread: &str,
    key: &str,
    options: &[&str],
    args: &[&str],
    log: Option<&str>,
) -> Result<(), Error> {
    use std::io::{Read, Write};
    let log = match log {
        Some(path) => PathBuf::from(path),
        None => state()?.join(format!("job-{}.log", std::process::id())),
    };
    let mut create = OpenOptions::new();
    create.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        create.mode(0o600);
    }
    let output = create.open(&log)?;
    let mut cmd = Command::new(env::current_exe()?);
    cmd.args(["job", "supervise", thread, key])
        .args(options)
        .arg("--")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(output);
    background(&mut cmd);
    let mut child = cmd.spawn()?;
    let mut signal = [0; 11];
    // Registration uses the Hub client's bounded GET and PUT requests.
    if child
        .stdout
        .take()
        .unwrap()
        .read_exact(&mut signal)
        .is_err()
        || &signal != b"registered\n"
        || child.stdin.take().unwrap().write_all(b"start\n").is_err()
    {
        drop(child.stdin.take());
        child.wait()?;
        return Err(format!("registration failed, see {}", log.display()).into());
    }
    println!("registered supervisor {} log {}", child.id(), log.display());
    Ok(())
}
