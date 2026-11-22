/** Live URL for a slug (matches api site-url helper). */
pub fn live_site_url(slug: &str, root: &str) -> String {
    format!("https://{slug}.{root}")
}
