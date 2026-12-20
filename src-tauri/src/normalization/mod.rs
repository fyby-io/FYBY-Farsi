pub mod tts_preprocess;

/// Unicode Zero-Width Non-Joiner (نیم‌فاصله).
pub const ZWNJ: char = '\u{200C}';

/// Folds Arabic Presentation Forms A & B (`U+FB50..=U+FDFF`, `U+FE70..=U+FEFF`)
/// frequently emitted by `pdf-extract` on Persian/Arabic PDFs back into canonical
/// Unicode characters while leaving ZWNJ (`U+200C`) and all other characters intact.
fn fold_arabic_presentation_form(ch: char) -> Option<&'static str> {
    match ch {
        // BOM / Zero-Width No-Break Space in Presentation Forms B block
        '\u{FEFF}' => Some(""),

        // Arabic Presentation Forms-A (Persian & extended letters)
        '\u{FB50}'..='\u{FB51}' => Some("\u{0627}"), // Alef Wasla -> ا
        '\u{FB56}'..='\u{FB59}' => Some("\u{067E}"), // Peh -> پ
        '\u{FB7A}'..='\u{FB7D}' => Some("\u{0686}"), // Tcheh -> چ
        '\u{FB8A}'..='\u{FB8B}' => Some("\u{0698}"), // Jeh -> ژ
        '\u{FB8E}'..='\u{FB91}' => Some("\u{06A9}"), // Keheh -> ک
        '\u{FB92}'..='\u{FB95}' => Some("\u{06AF}"), // Gaf -> گ
        '\u{FBA4}'..='\u{FBA5}' => Some("\u{0647}"), // Heh with Yeh above -> ه
        '\u{FBA6}'..='\u{FBA9}' => Some("\u{0647}"), // Heh Goal -> ه
        '\u{FBAA}'..='\u{FBAD}' => Some("\u{0647}"), // Heh Doachashmee -> ه
        '\u{FBAE}'..='\u{FBAF}' => Some("\u{06CC}"), // Yeh Barree -> ی
        '\u{FBE4}'..='\u{FBE7}' => Some("\u{06CC}"), // E -> ی
        '\u{FBEA}'..='\u{FBEB}' => Some("\u{0626}\u{0627}"), // Yeh Hamza + Alef
        '\u{FBEC}'..='\u{FBED}' => Some("\u{0626}\u{06D5}"), // Yeh Hamza + Ae
        '\u{FBEE}'..='\u{FBEF}' => Some("\u{0626}\u{0648}"), // Yeh Hamza + Waw
        '\u{FBFC}'..='\u{FBFF}' => Some("\u{06CC}"), // Farsi Yeh -> ی
        '\u{FDF2}' => Some("الله"),                  // Ligature Allah

        // Arabic Presentation Forms-B (spacing diacritics -> strip/combining)
        '\u{FE70}'..='\u{FE7F}' => Some(""),

        // Arabic Presentation Forms-B (standard letters: isolated / final / initial / medial)
        '\u{FE80}' => Some("\u{0621}"),              // Hamza ء
        '\u{FE81}'..='\u{FE82}' => Some("\u{0622}"), // Alef Madda آ
        '\u{FE83}'..='\u{FE84}' => Some("\u{0623}"), // Alef Hamza Above أ
        '\u{FE85}'..='\u{FE86}' => Some("\u{0624}"), // Waw Hamza ؤ
        '\u{FE87}'..='\u{FE88}' => Some("\u{0625}"), // Alef Hamza Below إ
        '\u{FE89}'..='\u{FE8C}' => Some("\u{0626}"), // Yeh Hamza ئ
        '\u{FE8D}'..='\u{FE8E}' => Some("\u{0627}"), // Alef ا
        '\u{FE8F}'..='\u{FE92}' => Some("\u{0628}"), // Beh ب
        '\u{FE93}'..='\u{FE94}' => Some("\u{0629}"), // Teh Marbuta ة
        '\u{FE95}'..='\u{FE98}' => Some("\u{062A}"), // Teh ت
        '\u{FE99}'..='\u{FE9C}' => Some("\u{062B}"), // Theh ث
        '\u{FE9D}'..='\u{FEA0}' => Some("\u{062C}"), // Jeem ج
        '\u{FEA1}'..='\u{FEA4}' => Some("\u{062D}"), // Hah ح
        '\u{FEA5}'..='\u{FEA8}' => Some("\u{062E}"), // Khah خ
        '\u{FEA9}'..='\u{FEAA}' => Some("\u{062F}"), // Dal د
        '\u{FEAB}'..='\u{FEAC}' => Some("\u{0630}"), // Thal ذ
        '\u{FEAD}'..='\u{FEAE}' => Some("\u{0631}"), // Reh ر
        '\u{FEAF}'..='\u{FEB0}' => Some("\u{0632}"), // Zain ز
        '\u{FEB1}'..='\u{FEB4}' => Some("\u{0633}"), // Seen س
        '\u{FEB5}'..='\u{FEB8}' => Some("\u{0634}"), // Sheen ش
        '\u{FEB9}'..='\u{FEBC}' => Some("\u{0635}"), // Sad ص
        '\u{FEBD}'..='\u{FEC0}' => Some("\u{0636}"), // Dad ض
        '\u{FEC1}'..='\u{FEC4}' => Some("\u{0637}"), // Tah ط
        '\u{FEC5}'..='\u{FEC8}' => Some("\u{0638}"), // Zah ظ
        '\u{FEC9}'..='\u{FECC}' => Some("\u{0639}"), // Ain ع
        '\u{FECD}'..='\u{FED0}' => Some("\u{063A}"), // Ghain غ
        '\u{FED1}'..='\u{FED4}' => Some("\u{0641}"), // Feh ف
        '\u{FED5}'..='\u{FED8}' => Some("\u{0642}"), // Qaf ق
        '\u{FED9}'..='\u{FEDC}' => Some("\u{06A9}"), // Kaf -> Persian ک
        '\u{FEDD}'..='\u{FEE0}' => Some("\u{0644}"), // Lam ل
        '\u{FEE1}'..='\u{FEE4}' => Some("\u{0645}"), // Meem م
        '\u{FEE5}'..='\u{FEE8}' => Some("\u{0646}"), // Noon ن
        '\u{FEE9}'..='\u{FEEC}' => Some("\u{0647}"), // Heh ه
        '\u{FEED}'..='\u{FEEE}' => Some("\u{0648}"), // Waw و
        '\u{FEEF}'..='\u{FEF0}' => Some("\u{06CC}"), // Alef Maksura -> Persian ی
        '\u{FEF1}'..='\u{FEF4}' => Some("\u{06CC}"), // Yeh -> Persian ی
        // Lam-Alef ligatures
        '\u{FEF5}'..='\u{FEF6}' => Some("\u{0644}\u{0622}"), // لآ
        '\u{FEF7}'..='\u{FEF8}' => Some("\u{0644}\u{0623}"), // لأ
        '\u{FEF9}'..='\u{FEFA}' => Some("\u{0644}\u{0625}"), // لإ
        '\u{FEFB}'..='\u{FEFC}' => Some("\u{0644}\u{0627}"), // لا
        _ => None,
    }
}

fn push_persian_preserve_zwnj(out: &mut String, ch: char) {
    match ch {
        // Arabic Kaf -> Persian Kaf
        '\u{0643}' | '\u{06AA}' => out.push('\u{06A9}'),
        // Arabic Yeh & Alef Maksura -> Persian Yeh
        '\u{064A}' | '\u{0649}' | '\u{06D2}' => out.push('\u{06CC}'),
        // Arabic Heh with Yeh above -> Heh
        '\u{06C0}' => out.push('\u{0647}'),
        // Strip Tatweel / Kashida elongation only if spurious
        '\u{0640}' => {}
        _ => out.push(ch),
    }
}

/// Normalizes Arabic/Persian character variants (including Arabic Presentation Forms A & B
/// commonly emitted by PDF extractors) while strictly preserving ZWNJ and keeping prose intact.
pub fn normalize_persian_preserve_zwnj(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if let Some(folded) = fold_arabic_presentation_form(ch) {
            for fch in folded.chars() {
                push_persian_preserve_zwnj(&mut out, fch);
            }
        } else {
            push_persian_preserve_zwnj(&mut out, ch);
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
            '\u{06F0}'..='\u{06F9}' => {
                char::from_u32('0' as u32 + (ch as u32 - 0x06F0)).unwrap_or(ch)
            }
            '\u{0660}'..='\u{0669}' => {
                char::from_u32('0' as u32 + (ch as u32 - 0x0660)).unwrap_or(ch)
            }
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

fn push_persian_core_search(out: &mut String, ch: char) {
    if is_persian_diacritic(ch) {
        return;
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

fn normalize_persian_core_search(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if let Some(folded) = fold_arabic_presentation_form(ch) {
            for fch in folded.chars() {
                push_persian_core_search(&mut out, fch);
            }
        } else {
            push_persian_core_search(&mut out, ch);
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

    #[test]
    fn folds_arabic_presentation_forms_from_pdf_extraction_preserving_zwnj() {
        // Presentation forms: کتاب (FB90 FE98 FE8E FE8F) + ZWNJ + ها (FEEB FE8E) + سلام (FEB3 FEFB FEE1) + پچژگ
        let pdf_text = "\u{FB90}\u{FE98}\u{FE8E}\u{FE8F}\u{200C}\u{FEEB}\u{FE8E} \u{FEB3}\u{FEFC}\u{FEE1} \u{FB58}\u{FB7C}\u{FB8A}\u{FB94}";
        let preserved = normalize_persian_preserve_zwnj(pdf_text);
        assert_eq!(preserved, "کتاب\u{200C}ها سلام پچژگ");
        let indexed = normalize_for_fts_index(pdf_text);
        assert!(indexed.contains("کتابها"));
        assert!(indexed.contains("سلام"));
        assert!(indexed.contains("پچژگ"));
    }
}
