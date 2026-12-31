//! Rough token estimation for memory budgeting.
//!
//! This is deliberately a cheap heuristic, not a tokenizer: LOCUS has zero
//! external dependencies and only needs an order-of-magnitude number to keep
//! core/retrieved memory inside its configured budgets.

/// Estimate the number of tokens in `text` as `ceil(chars / 4)`.
///
/// Counts Unicode scalar values (`chars`), not bytes, so non-ASCII text is
/// not over-counted. Four characters per token is a common rule of thumb for
/// English prose; Indonesian prose, code, and JSON tend to tokenize denser
/// or sparser than that, so treat the result as an estimate with roughly
/// ±30% error — fine for budgeting, not for billing. Empty text is 0.
pub fn estimate_tokens(text: &str) -> usize {
    let chars = text.chars().count();
    chars.div_ceil(4)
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
    fn counts_chars_not_bytes() {
        // 4 multibyte chars = 1 token by the chars/4 rule, not 8 bytes / 4.
        assert_eq!(estimate_tokens("éééé"), 1);
        assert_eq!(estimate_tokens(&"x".repeat(400)), 100);
    }

    #[test]
    fn total_and_budget() {
        assert_eq!(estimate_tokens_total(["abcd", "abcdefgh"]), 3);
        assert!(fits_budget("abcd", 1));
        assert!(!fits_budget("abcde", 1));
    }
}
