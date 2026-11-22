/** Minimal TTY prompts — no deps. Mirrors prompt.js. */
use crate::err::{err, R};
use crate::ui::cyan;
use std::io::{BufRead, IsTerminal, Write};

pub fn is_interactive() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

fn ask(question: &str) -> Option<String> {
    print!("{question}");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let stdin = std::io::stdin();
    let n = stdin.lock().read_line(&mut line).ok()?;
    if n == 0 {
        return None;
    }
    Some(line.trim().to_string())
}

/** Y/n confirm. Default yes when empty. Non-interactive → default_yes. */
pub fn confirm(question: &str, default_yes: bool) -> bool {
    if !is_interactive() {
        return default_yes;
    }
    let hint = if default_yes { "Y/n" } else { "y/N" };
    match ask(&format!("{question} [{hint}] ")) {
        None => default_yes,
        Some(ans) => {
            let ans = ans.to_lowercase();
            if ans.is_empty() {
                return default_yes;
            }
            ans == "y" || ans == "yes"
        }
    }
}

/** Numbered select. Returns the selected index. */
pub fn select_index(title: &str, labels: &[String], default_index: usize) -> R<usize> {
    if labels.is_empty() {
        return err("select: empty items");
    }
    if !is_interactive() {
        return Ok(default_index.min(labels.len() - 1));
    }
    eprintln!("{}", crate::ui::bold(title));
    for (i, label) in labels.iter().enumerate() {
        let mark = if i == default_index {
            cyan(">")
        } else {
            " ".to_string()
        };
        eprintln!("  {mark} {}. {label}", i + 1);
    }
    match ask(&format!(
        "Choose [1-{}] (Enter={}): ",
        labels.len(),
        default_index + 1
    )) {
        None => Ok(default_index.min(labels.len() - 1)),
        Some(raw) => {
            if raw.is_empty() {
                return Ok(default_index.min(labels.len() - 1));
            }
            match raw.parse::<usize>() {
                Ok(n) if n >= 1 && n <= labels.len() => Ok(n - 1),
                _ => err(format!("invalid choice: {raw}")),
            }
        }
    }
}
