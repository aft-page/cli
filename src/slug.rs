// Match api slug hint rules (title / package name / aft.json name).

/** True for /^[a-z0-9](?:[a-z0-9-]{0,46}[a-z0-9])?$/. */
pub fn is_valid_slug(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || b.len() > 48 {
        return false;
    }
    let first = b[0];
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    if b.len() == 1 {
        return true;
    }
    let last = b[b.len() - 1];
    if !(last.is_ascii_lowercase() || last.is_ascii_digit()) {
        return false;
    }
    b.iter()
        .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/**
 * Fold the accented Latin letters NFKD would decompose to an ASCII base.
 * `é` → `e`, `ç` → `c`, combining marks dropped. Covers Latin-1 Supplement and
 * Latin Extended-A, which is what package names and titles actually contain.
 */
fn fold_latin(c: char) -> Option<char> {
    let base = match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
        'ĥ' | 'ħ' => 'h',
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
        'ĵ' => 'j',
        'ķ' => 'k',
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' => 's',
        'ţ' | 'ť' | 'ŧ' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
        'ŵ' => 'w',
        'ý' | 'ÿ' | 'ŷ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        'æ' => 'a',
        'œ' => 'o',
        'ß' => 's',
        _ => return None,
    };
    Some(base)
}

pub fn sanitize_slug(raw: &str) -> Option<String> {
    let lowered: String = raw.to_lowercase();
    let mut kept = String::with_capacity(lowered.len());
    for c in lowered.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c.is_whitespace() {
            kept.push(c);
        } else if let Some(base) = fold_latin(c) {
            kept.push(base);
        }
        // Everything else (punctuation, other scripts) drops, like [^\w\s-].
    }
    let trimmed = kept.trim();

    // [\s_]+ → "-"
    let mut sep = String::new();
    let mut prev_sep = false;
    for c in trimmed.chars() {
        if c.is_whitespace() || c == '_' {
            if !prev_sep {
                sep.push('-');
                prev_sep = true;
            }
        } else {
            sep.push(c);
            prev_sep = false;
        }
    }
    // -+ → -
    let mut dedup = String::new();
    let mut prev_dash = false;
    for c in sep.chars() {
        if c == '-' {
            if !prev_dash {
                dedup.push('-');
                prev_dash = true;
            }
        } else {
            dedup.push(c);
            prev_dash = false;
        }
    }
    let trimmed_dashes = dedup.trim_matches('-');
    let sliced: String = trimmed_dashes.chars().take(48).collect();
    let final_slug = sliced.trim_end_matches('-').to_string();

    if final_slug.chars().count() < 2 {
        return None;
    }
    if !is_valid_slug(&final_slug) {
        return None;
    }
    Some(final_slug)
}
