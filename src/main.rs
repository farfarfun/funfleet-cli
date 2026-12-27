use std::{env, path::PathBuf};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [cmd] if cmd == "hub" => funfleet_api::hub().await?,
        [cmd, action, root] if cmd == "runner" && action == "start" => {
            let root = PathBuf::from(root).canonicalize()?;
            if !root.is_dir() {
                return Err("workspace must be a directory".into());
            }
            funfleet_api::runner(root).await?;
        }
        _ => return Err("usage: funfleet hub | funfleet runner start <workspace>".into()),
    }
    Ok(())
}
