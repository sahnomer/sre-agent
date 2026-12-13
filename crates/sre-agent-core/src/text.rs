//! Small text utilities shared by tool summarisers and the scorer: tokenisation with light
//! stemming, keyword-phrase recall and output truncation.

use std::collections::BTreeSet;

const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "for", "from", "has", "have", "in", "into", "is", "it", "its",
    "of", "on", "or", "that", "the", "their", "this", "to", "was", "were", "with", "after", "before", "than", "then",
    "there", "which", "while", "when", "not", "no", "all", "any", "but", "so", "via", "per", "up", "out", "our", "we",
    "they",
];

/// Lower-cases, splits on anything that is not alphanumeric, drops stopwords and applies a very
/// small suffix-stripping stemmer so `throttled`, `throttling` and `throttle` compare equal.
pub fn content_tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(|t| t.to_lowercase())
        .filter(|t| !STOPWORDS.contains(&t.as_str()))
        .map(|t| stem(&t))
        .collect()
}

/// Token set of a text, for membership tests.
pub fn token_set(text: &str) -> BTreeSet<String> {
    content_tokens(text).into_iter().collect()
}

/// A deliberately tiny stemmer: good enough for keyword overlap, predictable in tests.
pub fn stem(token: &str) -> String {
    if token.len() < 4 || !token.chars().all(|c| c.is_ascii_alphabetic()) {
        return token.to_string();
    }
    let mut t = token;
    for suffix in ["ing", "ed", "es", "s"] {
        if suffix == "s" && (t.ends_with("ss") || t.ends_with("us") || t.ends_with("is")) {
            break;
        }
        if let Some(stripped) = t.strip_suffix(suffix)
            && stripped.len() >= 3
        {
            t = stripped;
            break;
        }
    }
    let t = t.strip_suffix('e').filter(|s| s.len() >= 4).unwrap_or(t);
    t.to_string()
}

/// Fraction (0..=1) of the phrase's content tokens that occur in `haystack`.
/// An empty phrase counts as fully matched.
pub fn phrase_coverage(phrase: &str, haystack: &BTreeSet<String>) -> f64 {
    let tokens: BTreeSet<String> = content_tokens(phrase).into_iter().collect();
    if tokens.is_empty() {
        return 1.0;
    }
    let hit = tokens.iter().filter(|t| haystack.contains(*t)).count();
    hit as f64 / tokens.len() as f64
}

/// Mean coverage of several phrases (`None` when there are no phrases to score).
pub fn mean_phrase_coverage(phrases: &[String], text: &str) -> Option<f64> {
    if phrases.is_empty() {
        return None;
    }
    let hay = token_set(text);
    Some(phrases.iter().map(|p| phrase_coverage(p, &hay)).sum::<f64>() / phrases.len() as f64)
}

/// Identifier-like tokens (resource names, versions, ids, API names) — the parts of a sentence
/// that pin it to one specific thing. Used to recognise when a report blames a red herring.
pub fn distinctive_tokens(text: &str) -> BTreeSet<String> {
    text.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')' | '"' | '\'' | '`'))
        .map(|t| t.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|t| t.len() >= 3)
        .filter(|t| {
            let has_digit = t.chars().any(|c| c.is_ascii_digit());
            let has_sep = t.chars().any(|c| matches!(c, '/' | '-' | '.' | '_' | ':'));
            let inner_upper =
                t.chars().skip(1).any(|c| c.is_ascii_uppercase()) && t.chars().any(|c| c.is_ascii_lowercase());
            has_digit || has_sep || inner_upper
        })
        .map(|t| t.to_lowercase())
        .collect()
}

/// Truncates to at most `max_chars` characters, keeping the head and the tail (where errors
/// and the most recent lines usually are) and noting how much was dropped.
pub fn truncate_middle(s: &str, max_chars: usize) -> String {
    let total = s.chars().count();
    if total <= max_chars || max_chars < 64 {
        return s.to_string();
    }
    let keep_head = max_chars * 2 / 3;
    let keep_tail = max_chars - keep_head;
    let head: String = s.chars().take(keep_head).collect();
    let tail: String = s.chars().skip(total - keep_tail).collect();
    format!(
        "{head}\n… [{} chars truncated — narrow the query to see more] …\n{tail}",
        total - keep_head - keep_tail
    )
}

/// Truncates a single line/value to `max` characters with an ellipsis.
pub fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Normalises whitespace and case for verbatim-quote checks.
pub fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Stable 64-bit FNV-1a hash rendered as hex; used to fingerprint prompts in eval runs.
pub fn fingerprint(s: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stemming_unifies_inflections() {
        assert_eq!(stem("throttled"), stem("throttling"));
        assert_eq!(stem("throttle"), stem("throttled"));
        assert_eq!(stem("expired"), stem("expire"));
        assert_eq!(stem("pods"), "pod");
    }

    #[test]
    fn phrase_coverage_is_order_independent() {
        let hay = token_set("The cache grows without bound; fix the leak");
        assert_eq!(phrase_coverage("fix leak", &hay), 1.0);
        assert_eq!(phrase_coverage("bound cache", &hay), 1.0);
        assert_eq!(phrase_coverage("raise limit", &hay), 0.0);
    }

    #[test]
    fn distinctive_tokens_pick_identifiers() {
        let t = distinctive_tokens("orders-api deploy of image 2.7.4 (revision 13) by ImportCertificate");
        assert!(t.contains("orders-api"));
        assert!(t.contains("2.7.4"));
        assert!(t.contains("importcertificate"));
        assert!(!t.contains("deploy"));
        assert!(!t.contains("image"));
    }

    #[test]
    fn truncate_keeps_head_and_tail() {
        let s = "x".repeat(500) + "TAIL";
        let out = truncate_middle(&s, 100);
        assert!(out.len() < 220);
        assert!(out.ends_with("TAIL"));
        assert!(out.contains("truncated"));
    }

    #[test]
    fn fingerprint_is_stable() {
        assert_eq!(fingerprint("abc"), fingerprint("abc"));
        assert_ne!(fingerprint("abc"), fingerprint("abd"));
    }
}
