use super::{is_persian_diacritic, normalize_persian_preserve_zwnj, to_ascii_digits, ZWNJ};

/// Configuration for preparing Markdown/LLM responses for Persian TTS engines
/// (Piper / Sherpa-ONNX).
#[derive(Debug, Clone)]
pub struct TtsPreprocessOptions {
    /// If true, replaces fenced code blocks with a brief Farsi spoken cue;
    /// otherwise omits code blocks entirely.
    pub announce_code_blocks: bool,
    /// Convert standalone numbers into spoken Persian words.
    pub expand_numbers: bool,
}

impl Default for TtsPreprocessOptions {
    fn default() -> Self {
        Self {
            announce_code_blocks: true,
            expand_numbers: true,
        }
    }
}

/// Strips reasoning/chain-of-thought blocks (`<think>...</think>` and
/// `<thought>...</thought>`, including unclosed trailing blocks) while leaving
/// literal tags inside fenced code blocks untouched.
pub fn strip_thinking_blocks(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_code_fence = false;
    let mut fence_char = '`';
    let mut fence_len = 0usize;
    let mut in_think_close: Option<&'static str> = None;

    for (line_idx, raw_line) in input.split('\n').enumerate() {
        if line_idx > 0 && in_think_close.is_none() {
            out.push('\n');
        }

        let trimmed_start = raw_line.trim_start();
        if in_think_close.is_none() {
            let leading_spaces = raw_line.len() - trimmed_start.len();
            if leading_spaces <= 3 {
                if let Some(first) = trimmed_start.chars().next() {
                    if first == '`' || first == '~' {
                        let run = trimmed_start.chars().take_while(|&c| c == first).count();
                        if run >= 3 {
                            if !in_code_fence {
                                in_code_fence = true;
                                fence_char = first;
                                fence_len = run;
                                out.push_str(raw_line);
                                continue;
                            } else if first == fence_char
                                && run >= fence_len
                                && trimmed_start[run..].trim().is_empty()
                            {
                                in_code_fence = false;
                                out.push_str(raw_line);
                                continue;
                            }
                        }
                    }
                }
            }
        }

        if in_code_fence {
            out.push_str(raw_line);
            continue;
        }

        // Process think/thought tags within this line
        let mut cursor = raw_line;
        while !cursor.is_empty() {
            if let Some(close_tag) = in_think_close {
                let lower = cursor.to_ascii_lowercase();
                if let Some(pos) = lower.find(close_tag) {
                    cursor = &cursor[pos + close_tag.len()..];
                    in_think_close = None;
                } else {
                    break;
                }
            } else {
                let lower = cursor.to_ascii_lowercase();
                let next_think = lower.find("<think>").map(|p| (p, 7usize, "</think>"));
                let next_thought = lower.find("<thought>").map(|p| (p, 9usize, "</thought>"));
                let earliest = match (next_think, next_thought) {
                    (Some(a), Some(b)) => {
                        if a.0 <= b.0 {
                            Some(a)
                        } else {
                            Some(b)
                        }
                    }
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
                };

                if let Some((pos, open_len, close_tag)) = earliest {
                    out.push_str(&cursor[..pos]);
                    cursor = &cursor[pos + open_len..];
                    in_think_close = Some(close_tag);
                } else {
                    out.push_str(cursor);
                    break;
                }
            }
        }
    }

    out.trim().to_string()
}

/// Cleans Markdown, skips reasoning blocks, raw code blocks & URLs, normalizes
/// Persian orthography, and expands common abbreviations & numbers for natural
/// Farsi speech synthesis.
pub fn preprocess_for_tts(markdown: &str, opts: &TtsPreprocessOptions) -> String {
    let without_thoughts = strip_thinking_blocks(markdown);
    let mut cleaned = String::with_capacity(without_thoughts.len());
    let mut in_code_fence = false;
    let mut in_math_block = false;

    for raw_line in without_thoughts.lines() {
        let trimmed = raw_line.trim();

        // Handle fenced code blocks (``` or ~~~)
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            if !in_code_fence {
                in_code_fence = true;
                if opts.announce_code_blocks {
                    cleaned.push_str(" قطعه کد. ");
                }
            } else {
                in_code_fence = false;
            }
            continue;
        }
        if in_code_fence {
            continue;
        }

        // Handle display math blocks ($$)
        if trimmed == "$$"
            || (trimmed.starts_with("$$") && trimmed.ends_with("$$") && trimmed.len() > 2)
        {
            if trimmed == "$$" {
                in_math_block = !in_math_block;
                if in_math_block {
                    cleaned.push_str(" فرمول ریاضی. ");
                }
            } else {
                cleaned.push_str(" فرمول ریاضی. ");
            }
            continue;
        }
        if in_math_block {
            continue;
        }

        // Skip Markdown horizontal rules and table separator lines
        if is_markdown_separator(trimmed) {
            continue;
        }

        let line = strip_line_markdown_prefix(trimmed);
        if line.is_empty() {
            cleaned.push('\n');
            continue;
        }

        let inline_cleaned = strip_inline_markdown(&line);
        cleaned.push_str(&inline_cleaned);
        cleaned.push('\n');
    }

    // Normalize Persian characters, keep ZWNJ, remove stray diacritics that hurt Piper G2P
    let persian = normalize_persian_preserve_zwnj(&cleaned);
    let no_diacritics: String = persian
        .chars()
        .filter(|&c| !is_persian_diacritic(c))
        .collect();

    let expanded = expand_persian_symbols_and_abbrevs(&no_diacritics, opts.expand_numbers);
    collapse_whitespace(&expanded)
}

fn is_markdown_separator(line: &str) -> bool {
    if line.is_empty() {
        return false;
    }
    let chars_ok = line
        .chars()
        .all(|c| matches!(c, '-' | '*' | '_' | '|' | ':' | ' '));
    chars_ok && line.chars().any(|c| matches!(c, '-' | '*' | '_'))
}

fn strip_line_markdown_prefix(line: &str) -> String {
    let mut s = line.trim_start();
    // Strip ATX headings (#, ##, ...)
    if s.starts_with('#') {
        s = s.trim_start_matches('#').trim_start();
    }
    // Strip blockquotes
    while let Some(rest) = s.strip_prefix('>') {
        s = rest.trim_start();
    }
    // Strip bullet list markers
    for prefix in ["- ", "* ", "+ ", "• "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim_start();
            break;
        }
    }
    // Replace Markdown table pipes with natural pause
    if s.starts_with('|') && s.ends_with('|') {
        s.trim_matches('|')
            .split('|')
            .map(str::trim)
            .filter(|cell| !cell.is_empty())
            .collect::<Vec<_>>()
            .join("، ")
    } else {
        s.to_string()
    }
}

fn strip_inline_markdown(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < len {
        // Inline code: `code` -> skip raw technical identifiers or read cleanly if short Persian
        if chars[i] == '`' {
            let start = i + 1;
            let mut end = start;
            while end < len && chars[end] != '`' {
                end += 1;
            }
            if end < len {
                let inner: String = chars[start..end].iter().collect();
                let has_persian = inner
                    .chars()
                    .any(|c| ('\u{0600}'..='\u{06FF}').contains(&c));
                if has_persian {
                    out.push(' ');
                    out.push_str(&inner);
                    out.push(' ');
                }
                i = end + 1;
                continue;
            }
        }

        // Escaped dollar `\$` -> literal `$`
        if chars[i] == '\\' && i + 1 < len && chars[i + 1] == '$' {
            out.push('$');
            i += 2;
            continue;
        }

        // Inline math: $...$ with strict currency guard so "$100 تا $200" is never swallowed
        if chars[i] == '$' {
            let start = i + 1;
            let mut end = start;
            while end < len && chars[end] != '$' {
                end += 1;
            }
            if end < len && end > start && is_likely_inline_math(&chars, start, end) {
                out.push_str(" مقدار ریاضی ");
                i = end + 1;
                continue;
            }
        }

        // Images ![alt](url) -> keep alt
        if chars[i] == '!' && i + 1 < len && chars[i + 1] == '[' {
            i += 1; // fall through to link handling
        }

        // Links [label](url) -> keep label, drop URL
        if chars[i] == '[' {
            let label_start = i + 1;
            let mut label_end = label_start;
            while label_end < len && chars[label_end] != ']' {
                label_end += 1;
            }
            if label_end + 1 < len && chars[label_end + 1] == '(' {
                let mut url_end = label_end + 2;
                while url_end < len && chars[url_end] != ')' {
                    url_end += 1;
                }
                if url_end < len {
                    let label: String = chars[label_start..label_end].iter().collect();
                    out.push_str(&label);
                    i = url_end + 1;
                    continue;
                }
            }
        }

        // Strip HTML tags <...>
        if chars[i] == '<' {
            let mut end = i + 1;
            while end < len && chars[end] != '>' && end - i < 80 {
                end += 1;
            }
            if end < len && chars[end] == '>' {
                i = end + 1;
                continue;
            }
        }

        // Strip formatting characters (*, _, ~)
        if matches!(chars[i], '*' | '~') {
            i += 1;
            continue;
        }
        if chars[i] == '_'
            && (i == 0
                || chars[i - 1].is_whitespace()
                || i + 1 == len
                || chars[i + 1].is_whitespace())
        {
            i += 1;
            continue;
        }

        out.push(chars[i]);
        i += 1;
    }

    // Strip bare http(s):// and www. URLs
    let mut filtered_words = Vec::new();
    for word in out.split_whitespace() {
        let lower = word.to_ascii_lowercase();
        if lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("www.")
            || lower.starts_with("file://")
        {
            continue;
        }
        filtered_words.push(word);
    }

    filtered_words.join(" ")
}

/// Distinguishes genuine LaTeX inline math (`$x^2 + y$`, `$\alpha$`) from currency
/// expressions (`$100 تا $200`, `$50-$80`, `$100/$200`) so TTS never swallows prose.
fn is_likely_inline_math(chars: &[char], start: usize, end: usize) -> bool {
    if start >= end {
        return false;
    }
    let first = chars[start];
    let last = chars[end - 1];
    // Opening `$` followed by space or closing `$` preceded by space is not Pandoc/KaTeX math
    if first.is_whitespace() || last.is_whitespace() {
        return false;
    }
    // Closing `$` immediately followed by a digit strongly indicates a second currency amount (`$100 تا $200`)
    if let Some(&after) = chars.get(end + 1) {
        if after.is_ascii_digit() || ('\u{06F0}'..='\u{06F9}').contains(&after) {
            return false;
        }
    }
    // If content starts with a digit and its leading numeric token is immediately followed by
    // whitespace, `-`, `/`, `,`, or Persian prose (e.g. `$100 تا `, `$50-`), treat as currency.
    if first.is_ascii_digit() || ('\u{06F0}'..='\u{06F9}').contains(&first) {
        let mut idx = start;
        while idx < end
            && (chars[idx].is_ascii_digit()
                || ('\u{06F0}'..='\u{06F9}').contains(&chars[idx])
                || matches!(chars[idx], ',' | '.' | '٫' | '٬'))
        {
            idx += 1;
        }
        if idx == end {
            // Pure number like `$100$` is rarely math; treat as currency/number
            return false;
        }
        let next = chars[idx];
        if next.is_whitespace()
            || matches!(next, '-' | '–' | '—' | '/' | ',' | '،')
            || ('\u{0600}'..='\u{06FF}').contains(&next)
        {
            return false;
        }
    }
    // Contains Persian/Arabic prose words inside `$...$` -> almost certainly spanned currency amounts
    if chars[start..end]
        .iter()
        .any(|&c| ('\u{0600}'..='\u{06FF}').contains(&c))
    {
        return false;
    }
    true
}

fn replace_word_abbrev(input: &str, abbrev: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    let mut rest = input;
    while let Some(idx) = rest.find(abbrev) {
        let before = &rest[..idx];
        let boundary_ok = before
            .chars()
            .next_back()
            .is_none_or(|c| c.is_whitespace() || matches!(c, '،' | '.' | '؛' | ':' | '\n'));
        out.push_str(before);
        if boundary_ok {
            out.push_str(replacement);
        } else {
            out.push_str(abbrev);
        }
        rest = &rest[idx + abbrev.len()..];
    }
    out.push_str(rest);
    out
}

fn expand_persian_symbols_and_abbrevs(input: &str, expand_numbers: bool) -> String {
    let mut s = input
        .replace("°C", " درجه سانتی‌گراد ")
        .replace("°c", " درجه سانتی‌گراد ")
        .replace("°F", " درجه فارنهایت ")
        .replace(['%', '٪'], " درصد ")
        .replace("ه.ش", " هجری شمسی ")
        .replace("هـ.ش", " هجری شمسی ")
        .replace("...", "، ")
        .replace('…', "، ")
        .replace(['«', '»', '"'], " ")
        .replace(['(', ')'], "، ");

    s = replace_word_abbrev(&s, "د. ", "دکتر ");
    s = replace_word_abbrev(&s, "م. ", "مهندس ");
    s = replace_word_abbrev(&s, "ص. ", "صفحه ");

    if !expand_numbers {
        return s;
    }

    // Replace standalone numeric tokens (Persian or ASCII digits) with spoken Persian words
    let ascii = to_ascii_digits(&s);
    let mut result = String::with_capacity(ascii.len() + 32);
    let chars: Vec<char> = ascii.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            // Check for simple decimal number like 3.14
            if i + 1 < chars.len()
                && (chars[i] == '.' || chars[i] == '٫')
                && chars[i + 1].is_ascii_digit()
            {
                let int_str: String = chars[start..i].iter().collect();
                i += 1;
                let frac_start = i;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
                let frac_str: String = chars[frac_start..i].iter().collect();
                if let (Ok(int_val), Ok(frac_val)) =
                    (int_str.parse::<u64>(), frac_str.parse::<u64>())
                {
                    result.push(' ');
                    result.push_str(&number_to_persian_words(int_val));
                    result.push_str(" ممیز ");
                    result.push_str(&number_to_persian_words(frac_val));
                    result.push(' ');
                    continue;
                }
            }

            let num_str: String = chars[start..i].iter().collect();
            if num_str.len() <= 12 {
                if let Ok(val) = num_str.parse::<u64>() {
                    result.push(' ');
                    result.push_str(&number_to_persian_words(val));
                    result.push(' ');
                    continue;
                }
            }
            result.push_str(&num_str);
        } else {
            result.push(chars[i]);
            i += 1;
        }
    }

    s = result;
    s
}

/// Converts a non-negative integer (up to 999 billion) to natural Persian words.
pub fn number_to_persian_words(n: u64) -> String {
    if n == 0 {
        return "صفر".to_string();
    }

    const ONES: [&str; 10] = [
        "", "یک", "دو", "سه", "چهار", "پنج", "شش", "هفت", "هشت", "نه",
    ];
    const TEENS: [&str; 10] = [
        "ده",
        "یازده",
        "دوازده",
        "سیزده",
        "چهارده",
        "پانزده",
        "شانزده",
        "هفده",
        "هجده",
        "نوزده",
    ];
    const TENS: [&str; 10] = [
        "",
        "",
        "بیست",
        "سی",
        "چهل",
        "پنجاه",
        "شصت",
        "هفتاد",
        "هشتاد",
        "نود",
    ];
    const HUNDREDS: [&str; 10] = [
        "",
        "صد",
        "دویست",
        "سیصد",
        "چهارصد",
        "پانصد",
        "ششصد",
        "هفتصد",
        "هشتصد",
        "نهصد",
    ];
    const SCALES: [&str; 4] = ["", "هزار", "میلیون", "میلیارد"];

    fn chunk_to_words(chunk: u64) -> String {
        let mut parts = Vec::new();
        let h = (chunk / 100) as usize;
        let rem = chunk % 100;
        if h > 0 {
            parts.push(HUNDREDS[h]);
        }
        if (10..20).contains(&rem) {
            parts.push(TEENS[(rem - 10) as usize]);
        } else {
            let t = (rem / 10) as usize;
            let o = (rem % 10) as usize;
            if t > 0 {
                parts.push(TENS[t]);
            }
            if o > 0 {
                parts.push(ONES[o]);
            }
        }
        parts.join(" و ")
    }

    let mut groups = Vec::new();
    let mut rem = n;
    let mut scale_idx = 0usize;
    while rem > 0 && scale_idx < SCALES.len() {
        let chunk = rem % 1000;
        if chunk > 0 {
            let text = if chunk == 1 && scale_idx == 1 {
                "هزار".to_string()
            } else if scale_idx == 0 {
                chunk_to_words(chunk)
            } else {
                format!("{} {}", chunk_to_words(chunk), SCALES[scale_idx])
            };
            groups.push(text);
        }
        rem /= 1000;
        scale_idx += 1;
    }
    groups.reverse();
    groups.join(" و ")
}

fn collapse_whitespace(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_space = true;
    for ch in input.chars() {
        if ch == '\n' {
            if !out.ends_with('\n') && !out.is_empty() {
                out.push('\n');
            }
            last_space = true;
        } else if ch.is_whitespace() && ch != ZWNJ {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(ch);
            last_space = false;
        }
    }
    out.trim().to_string()
}

/// Splits preprocessed Persian text into speakable sentence chunks for low-latency
/// sentence-by-sentence TTS playback.
pub fn split_persian_sentences(text: &str) -> Vec<String> {
    let mut chunker = SentenceChunker::new();
    let mut sentences = chunker.push_text(text);
    if let Some(tail) = chunker.flush() {
        sentences.push(tail);
    }
    sentences
}

/// Incremental sentence boundary detector for streaming LLM tokens directly into
/// the Persian TTS worker queue. Automatically suppresses fenced code blocks and
/// `<think>...</think>` / `<thought>...</thought>` reasoning blocks so internal
/// chain-of-thought is never spoken aloud.
#[derive(Debug, Default)]
pub struct SentenceChunker {
    buffer: String,
    in_code_fence: bool,
    think_close_tag: Option<&'static str>,
}

impl SentenceChunker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds an incoming text delta (may be a partial word or multiple sentences)
    /// and returns any completed sentences ready for synthesis.
    pub fn push_text(&mut self, delta: &str) -> Vec<String> {
        let mut ready = Vec::new();
        for ch in delta.chars() {
            self.buffer.push(ch);

            // While inside a <think> or <thought> block, suppress all output until closing tag
            if let Some(close_tag) = self.think_close_tag {
                let lower = self.buffer.to_ascii_lowercase();
                if lower.ends_with(close_tag) {
                    self.think_close_tag = None;
                    self.buffer.clear();
                } else if self.buffer.len() > 64 {
                    let tail: String = self.buffer.chars().rev().take(16).collect();
                    self.buffer = tail.chars().rev().collect();
                }
                continue;
            }

            // Detect opening <think> or <thought> outside code fences
            if !self.in_code_fence && ch == '>' {
                let lower = self.buffer.to_ascii_lowercase();
                let matched = if lower.ends_with("<think>") {
                    Some((7usize, "</think>"))
                } else if lower.ends_with("<thought>") {
                    Some((9usize, "</thought>"))
                } else {
                    None
                };
                if let Some((tag_len, close_tag)) = matched {
                    let prefix_len = self.buffer.len().saturating_sub(tag_len);
                    let prefix = self.buffer[..prefix_len].trim().to_string();
                    if prefix.chars().any(|c| c.is_alphanumeric()) {
                        ready.push(prefix);
                    }
                    self.buffer.clear();
                    self.think_close_tag = Some(close_tag);
                    continue;
                }
            }

            // Track fenced code blocks during streaming so we don't speak code
            if self.buffer.ends_with("```") {
                self.in_code_fence = !self.in_code_fence;
                self.buffer.clear();
                if self.in_code_fence {
                    ready.push("قطعه کد.".to_string());
                }
                continue;
            }

            if self.in_code_fence {
                if self.buffer.len() > 256 {
                    // Keep only trailing backtick context
                    let tail: String = self.buffer.chars().rev().take(4).collect();
                    self.buffer = tail.chars().rev().collect();
                }
                continue;
            }

            let is_boundary = matches!(ch, '؟' | '?' | '!' | '؛' | ';' | '\n')
                || (ch == '.' && !is_decimal_dot(&self.buffer));

            if is_boundary {
                let candidate = self.buffer.trim();
                // Avoid emitting tiny 1-3 char fragments unless newline-terminated or already substantial
                if candidate.chars().count() >= 10 || (ch == '\n' && candidate.chars().count() >= 4)
                {
                    ready.push(candidate.to_string());
                    self.buffer.clear();
                }
            }
        }
        ready
    }

    /// Flushes any remaining buffered text when LLM generation finishes.
    pub fn flush(&mut self) -> Option<String> {
        if self.in_code_fence || self.think_close_tag.is_some() {
            self.buffer.clear();
            self.in_code_fence = false;
            self.think_close_tag = None;
            return None;
        }
        let trimmed = self.buffer.trim().to_string();
        self.buffer.clear();
        if trimmed.chars().any(|c| c.is_alphanumeric()) {
            Some(trimmed)
        } else {
            None
        }
    }
}

fn is_decimal_dot(buf: &str) -> bool {
    let mut rev = buf.chars().rev();
    if rev.next() != Some('.') {
        return false;
    }
    matches!(rev.next(), Some(c) if c.is_ascii_digit() || ('\u{06F0}'..='\u{06F9}').contains(&c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_code_blocks_and_urls_and_expands_persian_numbers() {
        let md = "## سلام دوست من!\nاین یک **متن** با [لینک](https://example.com) و دمای 25°C است.\n```rust\nfn main() {}\n```\nسال ۱۴۰۴ مبارک؟";
        let out = preprocess_for_tts(md, &TtsPreprocessOptions::default());
        assert!(!out.contains("fn main"));
        assert!(!out.contains("https://"));
        assert!(out.contains("بیست و پنج درجه سانتی‌گراد"));
        assert!(out.contains("هزار و چهارصد و چهار"));
        assert!(out.contains("قطعه کد."));
    }

    #[test]
    fn incremental_chunker_splits_farsi_sentences() {
        let mut chunker = SentenceChunker::new();
        let s1 = chunker.push_text("سلام! حال شما چطور است؟ ");
        assert!(!s1.is_empty());
        let s2 = chunker.push_text("امروز هوا عالی است");
        assert!(s2.is_empty());
        let tail = chunker.flush().unwrap();
        assert_eq!(tail, "امروز هوا عالی است");
    }

    #[test]
    fn converts_numbers_to_persian_words() {
        assert_eq!(number_to_persian_words(0), "صفر");
        assert_eq!(number_to_persian_words(1404), "هزار و چهارصد و چهار");
        assert_eq!(number_to_persian_words(25), "بیست و پنج");
        assert_eq!(number_to_persian_words(1_000_000), "یک میلیون");
    }

    #[test]
    fn strips_thinking_blocks_in_tts_and_chunker_without_touching_code() {
        let with_think =
            "<think>این یک تحلیل داخلی محرمانه است.</think>\nپاسخ نهایی برای کاربر اینجا است.";
        let stripped = strip_thinking_blocks(with_think);
        assert_eq!(stripped, "پاسخ نهایی برای کاربر اینجا است.");

        let with_code =
            "پاسخ:\n```xml\n<think>keep in code</think>\n```\n<thought>drop me</thought>\nپایان.";
        let stripped_code = strip_thinking_blocks(with_code);
        assert!(stripped_code.contains("<think>keep in code</think>"));
        assert!(!stripped_code.contains("drop me"));

        let tts = preprocess_for_tts(with_think, &TtsPreprocessOptions::default());
        assert!(!tts.contains("محرمانه"));
        assert!(tts.contains("پاسخ نهایی"));

        let mut chunker = SentenceChunker::new();
        let c1 = chunker.push_text("<think>بگذار فکر کنم. خیلی طولانی است!");
        assert!(c1.is_empty());
        let c2 = chunker.push_text("</think>سلام بر شما دوست گرامی! ");
        assert_eq!(c2, vec!["سلام بر شما دوست گرامی!"]);
        assert!(chunker.flush().is_none());

        // Unclosed <thought> must not flush spoken thoughts
        let mut unclosed = SentenceChunker::new();
        assert!(unclosed.push_text("<thought>در حال تحلیل...").is_empty());
        assert!(unclosed.flush().is_none());
    }

    #[test]
    fn currency_dollar_signs_are_not_swallowed_as_math() {
        let currency = "قیمت این محصول از $100 تا $200 دلار است.";
        let out = preprocess_for_tts(currency, &TtsPreprocessOptions::default());
        assert!(
            !out.contains("مقدار ریاضی"),
            "unexpected math replacement: {out}"
        );
        assert!(out.contains("صد"), "expected 100 spoken in Persian: {out}");
        assert!(
            out.contains("دویست"),
            "expected 200 spoken in Persian: {out}"
        );

        let genuine_math = "رابطه $x^2 + y^2 = z^2$ معروف است.";
        let out_math = preprocess_for_tts(genuine_math, &TtsPreprocessOptions::default());
        assert!(
            out_math.contains("مقدار ریاضی"),
            "expected math cue: {out_math}"
        );
    }
}
