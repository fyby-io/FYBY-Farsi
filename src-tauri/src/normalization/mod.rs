pub mod tts_preprocess;

/// Unicode Zero-Width Non-Joiner (نیم‌فاصله).
pub const ZWNJ: char = '\u{200C}';

/// Normalizes Arabic/Persian character variants while strictly preserving ZWNJ
/// and keeping user-entered prose intact for storage and display.
pub fn normalize_persian_preserve_zwnj(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            // Arabic Kaf -> Persian Kaf
            '\u{0643}' | '\u{06AA}' => out.push('\u{06A9}'),
            // Arabic Yeh & Alef Maksura -> Persian Yeh
            '\u{064A}' | '\u{0649}' | '\u{06D2}' => out.push('\u{06CC}'),
            // Arabic Heh with Yeh above -> Heh + ZWNJ? Keep standard Persian Heh-Yeh form as Heh
            '\u{06C0}' => {
                out.push('\u{0647}');
            }
            // Strip Tatweel / Kashida elongation only if spurious
            '\u{0640}' => {}
            _ => out.push(ch),
        }
    }
    out
}

/// Returns true if the character is an Arabic/Persian combining diacritic (harakat/tanwin/shadda).
pub fn is_persian_diacritic(ch: char) -> bool {
    matches!(
        ch,
        '\u{064B}'..='\u{065F}'
            | '\u{0670}'
            | '\u{06D6}'..='\u{06ED}'
            | '\u{0640}'
    )
}

/// Converts Persian (`۰-۹`) and Eastern Arabic (`٠-٩`) digits to ASCII `0-9`.
pub fn to_ascii_digits(input: &str) -> String {
    input
        .chars()
        .map(|ch| match ch {
            '\u{06F0}'..='\u{06F9}' => char::from_u32('0' as u32 + (ch as u32 - 0x06F0)).unwrap_or(ch),
            '\u{0660}'..='\u{0669}' => char::from_u32('0' as u32 + (ch as u32 - 0x0660)).unwrap_or(ch),
            _ => ch,
        })
        .collect()
}

/// Converts ASCII `0-9` digits to Persian digits (`۰-۹`).
pub fn to_persian_digits(input: &str) -> String {
    input
        .chars()
        .map(|ch| match ch {
            '0'..='9' => char::from_u32(0x06F0 + (ch as u32 - '0' as u32)).unwrap_or(ch),
            _ => ch,
        })
        .collect()
}

/// Produces a ZWNJ-safe, diacritic-free, Persian-normalized search representation
/// suitable for SQLite FTS5 indexing and query normalization.
///
/// Strategy for ZWNJ (`می‌خواهم`):
/// - Normalizes `ك -> ک`, `ي / ى -> ی`, `ة -> ه`, `أ / إ / آ -> ا` (for fuzzy search recall).
/// - Strips diacritics (`َ ِ ُ ّ ْ ً ٍ ٌ`) and kashida (`ـ`).
/// - Normalizes digits to ASCII `0-9`.
/// - Emits a joined form AND a space-split variant for ZWNJ-containing words during indexing
///   so queries for `می‌خواهم`, `می خواهم`, and `میخواهم` all hit the same FTS5 document!
pub fn normalize_for_fts_index(input: &str) -> String {
    let base = normalize_persian_core_search(input);
    if !base.contains(ZWNJ) {
        return base;
    }

    let mut tokens_extra = Vec::new();
    for raw_token in base.split_whitespace() {
        if raw_token.contains(ZWNJ) {
            let joined = raw_token.replace(ZWNJ, "");
            let spaced = raw_token.replace(ZWNJ, " ");
            tokens_extra.push(joined);
            tokens_extra.push(spaced);
        }
    }

    let primary = base.replace(ZWNJ, " ");
    if tokens_extra.is_empty() {
        primary
    } else {
        format!("{primary} {}", tokens_extra.join(" "))
    }
}

/// Normalizes a user FTS5 search query string into safe FTS5 MATCH tokens.
pub fn build_fts5_query(raw_query: &str) -> Option<String> {
    let norm = normalize_persian_core_search(raw_query);
    let cleaned = norm.replace(ZWNJ, " ");

    let terms: Vec<String> = cleaned
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|s| !s.is_empty())
        .map(|term| {
            // Escape double quotes and add prefix wildcard for responsive Persian search
            let escaped = term.replace('"', "");
            format!("\"{escaped}\"*")
        })
        .collect();

    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" AND "))
    }
}

fn normalize_persian_core_search(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if is_persian_diacritic(ch) {
            continue;
        }
        match ch {
            '\u{0643}' | '\u{06AA}' => out.push('\u{06A9}'), // ك -> ک
            '\u{064A}' | '\u{0649}' | '\u{06D2}' => out.push('\u{06CC}'), // ي / ى -> ی
            '\u{0629}' | '\u{06C0}' => out.push('\u{0647}'), // ة / ۀ -> ه
            '\u{0622}' | '\u{0623}' | '\u{0625}' => out.push('\u{0627}'), // آ أ إ -> ا
            '\u{0624}' => out.push('\u{0648}'),              // ؤ -> و
            '\u{0626}' => out.push('\u{06CC}'),              // ئ -> ی
            '\u{06F0}'..='\u{06F9}' => {
                out.push(char::from_u32('0' as u32 + (ch as u32 - 0x06F0)).unwrap_or(ch))
            }
            '\u{0660}'..='\u{0669}' => {
                out.push(char::from_u32('0' as u32 + (ch as u32 - 0x0660)).unwrap_or(ch))
            }
            c if c.is_ascii_uppercase() => out.push(c.to_ascii_lowercase()),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_zwnj_while_normalizing_arabic_forms() {
        let input = "كتاب‌هاي خوبي مي‌خوانم";
        let out = normalize_persian_preserve_zwnj(input);
        assert_eq!(out, "کتاب‌های خوبی می‌خوانم");
        assert!(out.contains(ZWNJ));
    }

    #[test]
    fn strips_diacritics_and_handles_zwnj_for_fts() {
        let input = "كِتابِ می‌خواهم ۱۴۰۴";
        let indexed = normalize_for_fts_index(input);
        assert!(indexed.contains("کتاب"));
        assert!(indexed.contains("می خواهم"));
        assert!(indexed.contains("میخواهم"));
        assert!(indexed.contains("1404"));
    }

    #[test]
    fn builds_safe_fts_query() {
        let q = build_fts5_query("كِتاب می‌خواهم").unwrap();
        assert_eq!(q, "\"کتاب\"* AND \"می\"* AND \"خواهم\"*");
        assert!(build_fts5_query("   !!!  ").is_none());
    }
}
