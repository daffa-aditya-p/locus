//! Rough token estimation for memory budgeting.
//!
//! This is deliberately a cheap heuristic, not a tokenizer: LOCUS has zero
//! external dependencies and only needs an order-of-magnitude number to keep
//! core/retrieved memory inside its configured budgets.

/// Estimate the number of tokens in `text` as `ceil(utf8_bytes / 4)`.
///
/// This is the ONE estimator for the whole workspace: `locus-memory`
/// re-exports it instead of keeping its own copy, so core/retrieved
/// budgets mean the same thing everywhere they are checked.
///
/// Byte-based, not `chars / 4`: chars/4 badly undercounts text whose
/// characters are multi-byte and tokenize densely — 4000 emoji
/// estimated 1000 tokens under chars/4 but are really ~4000 (one token
/// each, 4 UTF-8 bytes), and 4000 CJK characters estimated 1000 vs
/// ~3000 by bytes (3 bytes each). Undercounting is the dangerous
/// direction for a budget (memory silently overflows its allowance),
/// so the estimator errs high for non-ASCII: a 2-byte `é` counts as
/// half a token. ASCII (English/Indonesian prose, code, JSON) is
/// unchanged from chars/4. Treat the result as an estimate with
/// roughly ±30% error — fine for budgeting, not for billing. Empty
/// text is 0.
pub fn estimate_tokens(text: &str) -> usize {
    text.len().div_ceil(4)
}

/// Sum of [`estimate_tokens`] over several fragments.
pub fn estimate_tokens_total<'a, I>(texts: I) -> usize
where
    I: IntoIterator<Item = &'a str>,
{
    // Saturating: a budget check must never wrap/panic on absurd input.
    texts
        .into_iter()
        .map(estimate_tokens)
        .fold(0usize, usize::saturating_add)
}

/// Whether `text` fits inside a token `budget` (by estimate).
pub fn fits_budget(text: &str, budget: usize) -> bool {
    estimate_tokens(text) <= budget
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_short() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("a"), 1);
        assert_eq!(estimate_tokens("abcd"), 1);
        assert_eq!(estimate_tokens("abcde"), 2);
    }

    #[test]
    fn counts_bytes_not_chars() {
        // Bytes/4: 4 x 2-byte é = 8 bytes = 2 tokens (chars/4 said 1).
        assert_eq!(estimate_tokens("éééé"), 2);
        assert_eq!(estimate_tokens(&"x".repeat(400)), 100);
        // Emoji (4 bytes) ~1 token each; CJK (3 bytes) ~0.75 each.
        // chars/4 undercounted both by ~3-4x.
        assert_eq!(estimate_tokens(&"😀".repeat(4000)), 4000);
        assert_eq!(estimate_tokens(&"漢".repeat(4000)), 3000);
        assert_eq!(estimate_tokens(&"a".repeat(4000)), 1000);
    }

    #[test]
    fn total_and_budget() {
        assert_eq!(estimate_tokens_total(["abcd", "abcdefgh"]), 3);
        assert!(fits_budget("abcd", 1));
        assert!(!fits_budget("abcde", 1));
    }
}
