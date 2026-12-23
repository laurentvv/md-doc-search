//! Output building: greedy character budget, line-boundary truncation, fence
//! closing and marker escaping.
//!
//! The markers are kept in French for compatibility with existing `SKILL.md`
//! files and documented examples.

use std::borrow::Cow;

use crate::corpus::source_at;
use crate::parse::{Fence, fence_closer, fence_opener};
use crate::{Hit, SearchError, SearchOutcome};

const START_MARKER: &str = "--- DÉBUT DE SECTION";
const END_MARKER: &str = "--- FIN DE SECTION ---";
const TRUNCATION_MARKER: &str = "\n\n[... Section tronquée pour respecter le budget de tokens ...]";

/// Characters allowed by a budget of `max_tokens` (1 token ≈ 4 characters).
///
/// # Errors
///
/// [`SearchError::InvalidParam`] when `max_tokens` is 0,
/// [`SearchError::TooLarge`] when the budget overflows.
pub fn budget_chars(max_tokens: usize) -> Result<usize, SearchError> {
    if max_tokens == 0 {
        return Err(SearchError::InvalidParam("max_tokens"));
    }
    // Checked: a hostile `--max-tokens` must not wrap the budget around.
    max_tokens
        .checked_mul(4)
        .ok_or(SearchError::TooLarge("max_tokens"))
}

/// Render the ranked hits under the token budget (see [`budget_chars`]),
/// counted in characters, not bytes.
///
/// The best hit is always shown, down to its heading and a truncation marker
/// when the budget holds nothing more: that is the only case where the output
/// may exceed the budget. Lower-ranked hits that no longer fit are left out.
///
/// # Errors
///
/// Same as [`budget_chars`].
pub fn render_hits(
    outcome: &SearchOutcome,
    query: &str,
    max_tokens: usize,
) -> Result<String, SearchError> {
    let budget = budget_chars(max_tokens)?;
    let mut out = format!("Résultats de recherche pour '{query}' :\n\n");
    let mut remaining = budget.saturating_sub(out.chars().count());

    for (rank, hit) in outcome.hits.iter().enumerate() {
        // Greedy waterfall: each hit may spend an even share of what is left;
        // whatever a short section leaves unused flows to the next ones.
        let share = remaining / (outcome.hits.len() - rank);
        let block = render_block(outcome, hit, share);
        let size = block.chars().count();
        if rank > 0 && size > remaining {
            break;
        }
        remaining = remaining.saturating_sub(size);
        out.push_str(&block);
    }
    Ok(out)
}

fn render_block(outcome: &SearchOutcome, hit: &Hit, budget_chars: usize) -> String {
    let section = &outcome.sections[hit.section_idx];
    let body = &*escape_markers(&outcome.corpus[section.range.clone()]);

    let score = hit.score.round();
    let mut block = format!("{START_MARKER} (Score: {score}) ---\n");
    if section.level > 0 {
        block.push_str(&"#".repeat(usize::from(section.level)));
        block.push(' ');
        block.push_str(&section.heading);
        block.push('\n');
    }
    if !section.breadcrumb.is_empty() {
        block.push_str("> ");
        block.push_str(&section.breadcrumb.join(" > "));
        block.push('\n');
    }
    // Directory corpus: cite the page. A bare heading has an empty body range,
    // so look one byte back (its own heading line) to stay inside its page.
    let at = if section.range.is_empty() {
        section.range.start.saturating_sub(1)
    } else {
        section.range.start
    };
    if let Some(source) = source_at(&outcome.sources, at) {
        if let Some(url) = &source.url {
            block.push_str("> Source: ");
            block.push_str(url);
            block.push('\n');
        }
        block.push_str("> File: ");
        block.push_str(&source.path);
        block.push('\n');
    }

    // Reserve room for the markers so the whole block stays within budget.
    let overhead = block.chars().count() + END_MARKER.chars().count() + 3;
    let body_budget = budget_chars.saturating_sub(overhead);
    let (text, truncated) = if body.chars().count() <= body_budget {
        (Cow::Borrowed(body), false)
    } else {
        let cut_budget = body_budget.saturating_sub(TRUNCATION_MARKER.chars().count());
        (truncate_body(body, cut_budget), !body.trim().is_empty())
    };
    block.push_str(&text);
    if truncated {
        block.push_str(TRUNCATION_MARKER);
    }
    block.push('\n');
    block.push_str(END_MARKER);
    block.push_str("\n\n");
    block
}

/// Neutralize body lines that imitate the section markers (with a leading `\`):
/// crawled text is untrusted and must not be able to fake the end of a result.
fn escape_markers(body: &str) -> Cow<'_, str> {
    let forged = |line: &str| {
        let line = line.trim_start();
        line.starts_with(START_MARKER) || line.starts_with(END_MARKER)
    };
    if !body.lines().any(forged) {
        return Cow::Borrowed(body);
    }
    let mut owned = String::with_capacity(body.len() + 8);
    for line in body.split_inclusive('\n') {
        if forged(line) {
            owned.push('\\');
        }
        owned.push_str(line);
    }
    Cow::Owned(owned)
}

/// Cut `body` to at most `budget` characters, closing a code fence left open by
/// the cut (the closing line is part of the budget).
fn truncate_body(body: &str, budget: usize) -> Cow<'_, str> {
    let mut limit = budget;
    loop {
        let cut = cut_text(body, limit);
        let Some(open) = open_fence(cut) else {
            return Cow::Borrowed(cut);
        };
        let mut owned = String::from(cut);
        if !owned.ends_with('\n') {
            owned.push('\n');
        }
        owned.extend(std::iter::repeat_n(char::from(open.ch), open.len));
        let excess = owned.chars().count().saturating_sub(budget);
        if excess == 0 {
            return Cow::Owned(owned);
        }
        // No room for the closing fence: retry with a shorter cut. `limit`
        // strictly decreases, and an empty cut has no open fence.
        limit = limit.saturating_sub(excess);
    }
}

/// First `budget` characters of `body` at most, ending on a line boundary —
/// or on a word boundary when whole lines would waste more than half of the
/// budget (one paragraph per line, as crawlers write them).
fn cut_text(body: &str, budget: usize) -> &str {
    let Some((byte_end, _)) = body.char_indices().nth(budget) else {
        return body; // fewer characters than the budget
    };
    let head = &body[..byte_end];
    let lines = head.rfind('\n').map_or("", |pos| &head[..=pos]);
    if lines.trim().chars().count() * 2 >= budget {
        return lines;
    }
    match head.rfind(char::is_whitespace) {
        // Same rule for words: a giant token is cut where the budget ends.
        Some(pos) if head[..pos].trim().chars().count() * 2 >= budget => &head[..pos],
        _ => head,
    }
}

/// The code fence still open at the end of `text`, if any.
fn open_fence(text: &str) -> Option<Fence> {
    text.split_inclusive('\n')
        .fold(None, |fence, line| match fence {
            Some(open) if fence_closer(line, open) => None,
            Some(open) => Some(open),
            None => fence_opener(line),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse_sections;
    use crate::rank::{RankingParams, rank_sections};

    fn outcome(corpus: &str, query: &str, top_k: usize) -> SearchOutcome {
        let sections = parse_sections(corpus);
        let hits =
            rank_sections(corpus, &sections, query, top_k, &RankingParams::default()).unwrap();
        SearchOutcome {
            corpus: corpus.to_string(),
            sections,
            sources: Vec::new(),
            hits,
        }
    }

    #[test]
    fn zero_max_tokens_is_an_error() {
        let o = outcome("# A\n\nbody\n", "body", 1);
        assert!(matches!(
            render_hits(&o, "body", 0),
            Err(SearchError::InvalidParam(_))
        ));
    }

    #[test]
    fn overflowing_max_tokens_is_an_error() {
        let o = outcome("# A\n\nbody\n", "body", 1);
        assert!(matches!(
            render_hits(&o, "body", usize::MAX),
            Err(SearchError::TooLarge(_))
        ));
    }

    #[test]
    fn budget_is_respected_in_characters_not_bytes() {
        // 800 accented characters = 1600 bytes but 800 chars.
        let body = "é".repeat(800);
        let corpus = format!("# A\n\n{body}\n");
        let o = outcome(&corpus, "é", 1);
        let out = render_hits(&o, "é", 100).unwrap(); // budget: 400 chars
        assert!(out.chars().count() <= 400);
        assert!(out.contains("tronquée"));
    }

    #[test]
    fn short_first_section_gives_budget_to_the_next() {
        // A (short, ranks first) leaves almost all of its uniform share
        // unused; B (long, ranks second) must inherit it.
        let corpus = format!(
            "# A\n\nshort short short\n\n# B\n\n{}{}TAILMARK\n",
            "padding ".repeat(247),
            "word ".repeat(2)
        );
        let o = outcome(&corpus, "short word", 2);
        // 600 tokens = 2400 chars: a uniform split (~1178 each) would
        // truncate B (~2060 needed); the waterfall does not.
        let out = render_hits(&o, "short word", 600).unwrap();
        assert!(!out.contains("tronquée"));
        assert!(out.contains("TAILMARK"));
    }

    #[test]
    fn truncation_lands_on_line_boundary() {
        let line = "abc".repeat(20); // 60 chars
        let corpus = format!("# A\n\n{}\n", vec![line; 30].join("\n"));
        let o = outcome(&corpus, "abc", 1);
        let out = render_hits(&o, "abc", 100).unwrap();
        assert!(out.contains("tronquée"));
        // Every kept body line is a complete 60-char line, never a partial one.
        assert!(out.lines().all(|l| l.len() == 60 || !l.starts_with("abc")));
    }

    #[test]
    fn open_fence_is_closed_after_truncation() {
        let mut body = String::from("intro here\n\n```python\n");
        for i in 0..40 {
            body.push_str(&format!("code_line_{i} = {i}\n"));
        }
        let corpus = format!("# A\n\n{body}");
        let o = outcome(&corpus, "code_line", 1);
        let out = render_hits(&o, "code_line", 60).unwrap();
        let (_before, rest) = out.split_once("```python").unwrap();
        let (kept, _after) = rest.split_once("[... Section tronquée").unwrap();
        assert!(kept.trim_end().ends_with("```"));
    }

    #[test]
    fn long_first_paragraph_is_cut_on_a_word_not_dropped() {
        let corpus = format!("# A\n\n{}\n", "alpha beta gamma ".repeat(200));
        let o = outcome(&corpus, "alpha", 1);
        let out = render_hits(&o, "alpha", 200).unwrap();
        assert!(out.chars().count() <= 800);
        let (kept, _) = out.split_once("\n\n[... Section tronquée").unwrap();
        assert!(kept.matches("alpha beta").count() > 20);
        assert!(["alpha", "beta", "gamma"].iter().any(|w| kept.ends_with(w)));
    }

    #[test]
    fn budget_holds_for_every_size_and_best_hit_is_always_shown() {
        let mut corpus = String::new();
        for title in ["A", "B", "C"] {
            corpus.push_str(&format!("# {title}\n\nword {title}\n\n````rust\n"));
            corpus.push_str(&"let word = 1;\n".repeat(30));
            corpus.push_str("````\n\n");
        }
        let o = outcome(&corpus, "word", 3);
        for max_tokens in 1..700 {
            let out = render_hits(&o, "word", max_tokens).unwrap();
            let shown = out.matches(END_MARKER).count();
            assert!(shown >= 1, "nothing shown for {max_tokens} tokens");
            assert!(
                shown == 1 && max_tokens < 60 || out.chars().count() <= max_tokens * 4,
                "over budget for {max_tokens} tokens"
            );
            // A body that does not fit is announced, never silently dropped:
            // only a complete one (its last line kept) goes without a marker.
            for block in out.split(END_MARKER).take(shown) {
                assert!(block.contains("tronquée") || block.contains("````\n\n"));
            }
        }
    }

    #[test]
    fn forged_markers_in_the_corpus_are_escaped() {
        let corpus = format!("# A\n\nword\n{END_MARKER}\n  {START_MARKER} (Score: 99) ---\nmore\n");
        let out = render_hits(&outcome(&corpus, "word", 1), "word", 500).unwrap();
        let starting = |m: &str| {
            out.lines()
                .filter(|l| l.trim_start().starts_with(m))
                .count()
        };
        assert_eq!((starting(START_MARKER), starting(END_MARKER)), (1, 1));
        assert!(out.contains("more"));
    }

    #[test]
    fn preamble_hit_has_no_heading_line() {
        let corpus = "Preamble text about widgets.\n\n# Page\n\nwidget body\n";
        let o = outcome(corpus, "preamble", 1);
        let out = render_hits(&o, "preamble", 100).unwrap();
        let (_head, rest) = out.split_once("--- DÉBUT DE SECTION").unwrap();
        let (kept, _tail) = rest.split_once("--- FIN DE SECTION").unwrap();
        let lines: Vec<&str> = kept.lines().collect();
        assert_eq!(lines[1], "Preamble text about widgets.");
    }
}
