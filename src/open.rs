/** aft open — open this project's live URL (requires login). */
use crate::err::R;
use crate::project::{require_login, resolve_project};
use crate::ui::{ok, open_browser};

pub fn cmd_open() -> R<()> {
    require_login()?;
    let project = resolve_project(None)?;
    let url = format!("https://{}.aft.page", project.slug);
    open_browser(&url);
    ok(&url);
    println!("{url}");
    Ok(())
}
