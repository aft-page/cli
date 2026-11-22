/** Install the aft.page Agent Plugin. */
use crate::err::{CliError, R};
use std::process::Command;

pub fn cmd_plugins(args: &[String]) -> R<()> {
    if args.first().map(|s| s.as_str()) != Some("add") {
        eprintln!("Usage: aft plugins add");
        return Err(CliError::printed(1));
    }
    let status = Command::new("npx")
        .args(["--yes", "plugins", "add", "aft-page/plugins"])
        .status();
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(CliError::printed(s.code().unwrap_or(1))),
        Err(_) => Err(CliError::printed(1)),
    }
}
