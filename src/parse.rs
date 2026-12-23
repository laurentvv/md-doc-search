//! Section slicing: turns raw corpus Markdown into [`Section`]s.
//!
//! The scanner is line-based and CommonMark-flavoured where it matters for
//! search:
//!
//! - fenced code blocks (backtick or tilde fences) never emit headings,
//!   whatever their content (a `# comment` inside a Python block stays body
//!   text);
//! - a closing fence must use the same character and be at least as long as
//!   the opening one;
//! - headings may be indented by 0-3 spaces; deeper indentation is code and
//!   never a heading;
//! - Setext underlines (`Title` followed by `====` or `----`) start a section
//!   only under a one-line paragraph: a `---` that follows a blank line stays a
//!   thematic break, and so does one glued under several text lines (crawled
//!   API pages use it as a separator after a method description, where it
//!   would otherwise turn the whole text block into a giant heading), a list
//!   item, a block quote or a deeper heading (or text glued to one of these);
//! - headings deeper than `max_level` (3 by default, up to 6), Setext ones
//!   included, do not split sections;
//! - the text before the first heading is indexed as a preamble section
//!   (level 0) instead of being dropped;
//! - sections whose body is empty (a bare heading like `## Options`) stay in
//!   the index with `has_body = false` — their title text remains findable,
//!   and ranking penalizes them so they cannot steal a top-k slot from
//!   sections with real content.

use std::ops::Range;

/// Deepest heading level that starts a section by default (`###`).
pub const DEFAULT_MAX_LEVEL: u8 = 3;
/// Deepest heading level Markdown allows (`######`).
pub const MAX_LEVEL_LIMIT: u8 = 6;

/// One searchable slice of the corpus.
#[derive(Debug, Clone)]
pub struct Section {
    /// Byte range of the section body in the corpus (heading line excluded).
    pub range: Range<usize>,
    /// Heading level: 0 for the preamble (text before the first heading),
    /// 1 to the configured maximum otherwise.
    pub level: u8,
    /// Own heading text without the leading `#`s (empty for the preamble).
    pub heading: String,
    /// Titles of the enclosing headings, outermost first (page H1, then H2).
    pub breadcrumb: Vec<String>,
    /// False for a bare heading (no body until the next heading). Such
    /// sections stay indexed so their title text is findable, but ranking
    /// penalizes them (see `RankingParams::empty_body_factor`).
    pub has_body: bool,
    /// Name of the page the section belongs to in a directory corpus (front
    /// matter `title` and file stem); empty for a single-file corpus. Ranking
    /// treats it as page context, like an ancestor heading.
    pub page: String,
    /// File stem of the page in a directory corpus, lowercase, without `.md`
    /// nor a man-page section suffix (`chronyc.1.en.md` -> `chronyc`); empty
    /// for a single-file corpus.
    pub page_stem: String,
}

/// An open fenced code block.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Fence {
    pub(crate) ch: u8,
    pub(crate) len: usize,
}

/// If `line` opens a fenced code block, its fence character and length.
pub(crate) fn fence_opener(line: &str) -> Option<Fence> {
    let rest = strip_up_to_3_spaces(line)?;
    let ch = *rest.as_bytes().first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let len = rest.bytes().take_while(|&b| b == ch).count();
    if len < 3 {
        return None;
    }
    let info = &rest[len..];
    // CommonMark: the info string of a backtick fence must not contain backticks.
    if ch == b'`' && info.contains('`') {
        return None;
    }
    Some(Fence { ch, len })
}

/// True if `line` closes a fence opened with `fence`.
pub(crate) fn fence_closer(line: &str, fence: Fence) -> bool {
    let Some(rest) = strip_up_to_3_spaces(line) else {
        return false;
    };
    let run = rest.bytes().take_while(|&b| b == fence.ch).count();
    run >= fence.len && rest[run..].trim().is_empty()
}

/// The line stripped of up to 3 leading spaces, or None when indented 4+
/// spaces (an indented code block line can never be a heading or a fence).
fn strip_up_to_3_spaces(line: &str) -> Option<&str> {
    let stripped = line.trim_start_matches(' ');
    (line.len() - stripped.len() < 4).then_some(stripped)
}

/// ATX heading `(level, text)` of `line`, levels 1 to `max_level` only.
fn atx_heading(line: &str, max_level: u8) -> Option<(u8, &str)> {
    let rest = strip_up_to_3_spaces(line)?;
    let hashes = rest.bytes().take_while(|&b| b == b'#').count();
    let level = u8::try_from(hashes).ok()?;
    if level == 0 || level > max_level {
        return None;
    }
    let after = &rest[hashes..];
    let text = after.trim();
    // `#foo` is not a heading: a space or tab must follow the hashes.
    if !text.is_empty() && !after.starts_with([' ', '\t']) {
        return None;
    }
    Some((level, strip_closing_sequence(text)))
}

/// Drop an ATX closing sequence (`## Foo ##` -> heading text `Foo`): trailing
/// `#`s count as a closing sequence only when preceded by a space/tab or when
/// they are the whole text (an empty heading), per CommonMark.
fn strip_closing_sequence(text: &str) -> &str {
    let trimmed = text.trim_end();
    let content_end = trimmed.trim_end_matches('#').len();
    if content_end == trimmed.len() {
        return text; // no trailing hashes
    }
    let before = &trimmed[..content_end];
    if before.is_empty() || before.ends_with(' ') || before.ends_with('\t') {
        before.trim_end()
    } else {
        text
    }
}

/// Setext underline level (1 for `=`, 2 for `-`) if `line` is a bare
/// underline run; combined with a pending paragraph, it closes a heading.
fn setext_underline(line: &str) -> Option<u8> {
    let rest = strip_up_to_3_spaces(line)?;
    let run = rest.trim_end();
    let ch = *run.as_bytes().first()?;
    if ch != b'=' && ch != b'-' {
        return None;
    }
    run.bytes()
        .all(|b| b == ch)
        .then_some(if ch == b'=' { 1 } else { 2 })
}

/// True when `line` is a thematic break: three or more `*`, `_` or `-`, spaces
/// allowed between them (a bare `---` is handled as a Setext underline first).
fn thematic_break(line: &str) -> bool {
    let Some(rest) = strip_up_to_3_spaces(line) else {
        return false;
    };
    let mut marks = rest.chars().filter(|c| !c.is_whitespace());
    let Some(first @ ('*' | '_' | '-')) = marks.next() else {
        return false;
    };
    let mut len = 1;
    marks.all(|c| {
        len += 1;
        c == first
    }) && len >= 3
}

/// True when `text` (a trimmed line) opens a list item, a block quote or an ATX
/// heading (deeper than the configured maximum: the others are handled before
/// this check). A `---` glued under such a line, or under the text glued to it,
/// is a separator, never a Setext underline: crawled pages end that way
/// (`#### Run` / one sentence / `---`), while nobody writes a title there.
fn opens_block(text: &str) -> bool {
    if text.starts_with('>') || atx_heading(text, MAX_LEVEL_LIMIT).is_some() {
        return true;
    }
    let after_marker = match text.strip_prefix(['-', '*', '+']) {
        Some(rest) => Some(rest),
        None => {
            // CommonMark: an ordered list marker has 1 to 9 digits.
            let digits = text.bytes().take_while(u8::is_ascii_digit).count();
            (1..=9)
                .contains(&digits)
                .then(|| text[digits..].strip_prefix(['.', ')']))
                .flatten()
        }
    };
    after_marker.is_some_and(|rest| rest.starts_with([' ', '\t']))
}

/// Text block above the current line, tracked to detect Setext underlines.
#[derive(Clone, Copy)]
enum Pending<'a> {
    /// Blank line, heading, thematic break or code: nothing to underline.
    None,
    /// A one-line paragraph: the only block a Setext underline can promote.
    OneLine { start: usize, text: &'a str },
    /// Several lines, a list item, a quote...: `---` under it is a separator.
    Other,
}

/// Sections found so far, plus the one being read.
struct Slicer<'a> {
    content: &'a str,
    sections: Vec<Section>,
    /// Open headings, outermost first; the last one is the current section
    /// (empty while reading the preamble).
    stack: Vec<(u8, &'a str)>,
    /// Where the current section body starts.
    body_start: usize,
}

impl<'a> Slicer<'a> {
    /// End the current section at `body_end` and start the one titled
    /// `heading`, whose body begins at `body_start`.
    fn open(&mut self, level: u8, heading: &'a str, body_end: usize, body_start: usize) {
        self.flush(body_end);
        while self.stack.last().is_some_and(|&(l, _)| l >= level) {
            self.stack.pop();
        }
        self.stack.push((level, heading));
        self.body_start = body_start;
    }

    /// Push the current section. Bare headings (empty body) are kept in the
    /// index so a word that exists only on such a heading remains findable;
    /// ranking penalizes them via `has_body`.
    fn flush(&mut self, body_end: usize) {
        let range = self.body_start..body_end;
        let has_body = !self.content[range.clone()].trim().is_empty();
        let (level, heading, ancestors) = match self.stack.split_last() {
            Some((&(level, heading), ancestors)) => (level, heading, ancestors),
            None => (0, "", &[][..]),
        };
        // An empty preamble (file starting with a heading) holds nothing
        // indexable; bare headings (heading without body) are kept.
        if heading.is_empty() && !has_body {
            return;
        }
        self.sections.push(Section {
            range,
            level,
            heading: heading.to_string(),
            breadcrumb: ancestors.iter().map(|(_, t)| (*t).to_string()).collect(),
            has_body,
            page: String::new(),
            page_stem: String::new(),
        });
    }
}

/// Split `content` into sections, in document order, on `#`..`###` headings.
#[must_use]
pub fn parse_sections(content: &str) -> Vec<Section> {
    parse_sections_with(content, DEFAULT_MAX_LEVEL)
}

/// Like [`parse_sections`], with headings up to level `max_level` (clamped to
/// 1..=6) starting a section; deeper ones stay in their parent's body.
#[must_use]
pub fn parse_sections_with(content: &str, max_level: u8) -> Vec<Section> {
    let max_level = max_level.clamp(1, MAX_LEVEL_LIMIT);
    let mut slicer = Slicer {
        content,
        sections: Vec::new(),
        stack: Vec::new(),
        body_start: 0,
    };
    let mut fence: Option<Fence> = None;
    let mut pending = Pending::None;

    let mut offset = 0usize;
    for line in content.split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();

        if let Some(open) = fence {
            if fence_closer(line, open) {
                fence = None;
            }
            continue; // inside code: never a heading, never a paragraph line
        }
        if let Some(open) = fence_opener(line) {
            fence = Some(open);
            pending = Pending::None;
            continue; // the fence line itself is body
        }
        if let Some((level, text)) = atx_heading(line, max_level) {
            slicer.open(level, text, line_start, offset);
            pending = Pending::None;
            continue;
        }
        if let Some(level) = setext_underline(line) {
            // The pending line becomes the heading of a new section, and the
            // current section ends where that line started. Otherwise this is
            // a bare thematic break: ordinary body line.
            if let Pending::OneLine { start, text } = pending {
                if level <= max_level {
                    slicer.open(level, text, start, offset);
                }
            }
            pending = Pending::None;
            continue;
        }

        // A one-line block: it ends the paragraph above and stays in the body.
        if thematic_break(line) {
            pending = Pending::None;
            continue;
        }

        let text = line.trim();
        pending = match pending {
            _ if text.is_empty() => Pending::None,
            // Only a line indented by less than 4 spaces may start a paragraph
            // (deeper indentation, or a tab, is an indented code block).
            Pending::None => match strip_up_to_3_spaces(line) {
                Some(rest) if rest.starts_with('\t') => Pending::None,
                None => Pending::None,
                Some(_) if opens_block(text) => Pending::Other,
                Some(_) => Pending::OneLine {
                    start: line_start,
                    text,
                },
            },
            Pending::OneLine { .. } | Pending::Other => Pending::Other,
        };
    }

    slicer.flush(content.len());
    slicer.sections
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headings(content: &str) -> Vec<(u8, String, Vec<String>)> {
        parse_sections(content)
            .into_iter()
            .map(|s| (s.level, s.heading, s.breadcrumb))
            .collect()
    }

    fn bodies(content: &str) -> Vec<String> {
        parse_sections(content)
            .into_iter()
            .map(|s| content[s.range.clone()].to_string())
            .collect()
    }

    #[test]
    fn heading_inside_code_fence_is_body() {
        let content = "# Page\n\n```python\n# not a heading\nx = 1\n```\n\n## Real\n\nbody\n";
        assert_eq!(
            headings(content),
            vec![
                (1u8, "Page".to_string(), vec![]),
                (2u8, "Real".to_string(), vec!["Page".to_string()]),
            ]
        );
        assert!(bodies(content)[0].contains("# not a heading"));
    }

    #[test]
    fn tilde_fence_is_respected() {
        let content = "# Page\n\n~~~\n# not a heading either\n~~~\n\n## Real\n\nbody\n";
        assert_eq!(headings(content).len(), 2);
        assert!(bodies(content)[0].contains("# not a heading either"));
    }

    #[test]
    fn closing_fence_must_be_at_least_as_long() {
        let content = "# T\n\n````\n``` inner\nstill code\n````\n\n## After\n\nb\n";
        assert_eq!(headings(content).len(), 2);
        assert!(bodies(content)[0].contains("still code"));
    }

    #[test]
    fn preamble_is_indexed() {
        let content = "Intro text.\n\n# Page\n\nbody\n";
        let secs = parse_sections(content);
        assert_eq!(secs[0].level, 0);
        assert!(secs[0].heading.is_empty());
        assert_eq!(&content[secs[0].range.clone()], "Intro text.\n\n");
        assert_eq!(secs[1].heading, "Page");
    }

    #[test]
    fn setext_headings_split() {
        let content = "Title line\n===\n\nbody one\n\nSub\n---\n\nbody two\n";
        assert_eq!(
            headings(content),
            vec![
                (1u8, "Title line".to_string(), vec![]),
                (2u8, "Sub".to_string(), vec!["Title line".to_string()]),
            ]
        );
        let bs = bodies(content);
        assert_eq!(bs[0], "\nbody one\n\n");
        assert_eq!(bs[1], "\nbody two\n");
    }

    #[test]
    fn thematic_break_after_blank_line_is_not_a_heading() {
        let content = "Para\n\n---\n\n# Page\n\nb\n";
        assert_eq!(
            headings(content),
            vec![
                (0u8, String::new(), vec![]),
                (1u8, "Page".to_string(), vec![])
            ]
        );
        assert!(bodies(content)[0].contains("---"));
    }

    #[test]
    fn heading_indent_and_hash_rules() {
        let content = "    # indented code\n\n# yes\n\n##also not\n\n  ## also\n\nbody of also\n\n   ### three\n\n#### four stays body\n";
        assert_eq!(
            headings(content)
                .into_iter()
                .map(|(l, t, _)| (l, t))
                .collect::<Vec<_>>(),
            vec![
                (0u8, String::new()),
                (1u8, "yes".to_string()),
                (2u8, "also".to_string()),
                (3u8, "three".to_string()),
            ]
        );
        let secs = parse_sections(content);
        let find = |name: &str| secs.iter().find(|s| s.heading == name).unwrap();
        assert_eq!(find("also").breadcrumb, ["yes"]);
        assert_eq!(find("three").breadcrumb, ["yes", "also"]);
        assert!(bodies(content)[0].contains("# indented code"));
    }

    #[test]
    fn atx_closing_sequence_is_stripped_but_only_valid_ones() {
        let content = "# Page ##\n\nbody\n\n### bar ### b\nstill same section\n";
        assert_eq!(
            headings(content)
                .into_iter()
                .map(|(l, t, _)| (l, t))
                .collect::<Vec<_>>(),
            vec![(1u8, "Page".to_string()), (3u8, "bar ### b".to_string())]
        );
        // `#foo#`-style: no space before the hashes, they stay in the text.
        assert_eq!(headings("# foo#\n\nb\n")[0].1, "foo#".to_string());
    }

    #[test]
    fn setext_underline_under_a_multi_line_block_is_a_separator() {
        // Crawled API pages glue `---` right under the last description line.
        let content = "# Class

void **a**() 
Sets a.
void **b**() 
Sets b.
---

### next

x
";
        let hs = headings(content);
        assert_eq!(
            hs.iter().map(|h| h.1.as_str()).collect::<Vec<_>>(),
            ["Class", "next"]
        );
        assert!(bodies(content)[0].contains("Sets b."));
    }

    #[test]
    fn max_level_makes_deeper_headings_split() {
        let content = "# P

#### Deep

d body

###### Deepest

x
";
        let secs = parse_sections_with(content, 6);
        assert_eq!(
            secs.iter()
                .map(|s| (s.level, s.heading.as_str()))
                .collect::<Vec<_>>(),
            [(1, "P"), (4, "Deep"), (6, "Deepest")]
        );
        assert_eq!(secs[2].breadcrumb, ["P", "Deep"]);
        // 7+ hashes are never a heading; out-of-range levels are clamped.
        assert_eq!(
            parse_sections_with(
                "####### x
",
                9
            )
            .len(),
            1
        );
        assert_eq!(parse_sections_with(content, 0).len(), 1);
        // Default behaviour is unchanged.
        assert_eq!(parse_sections(content).len(), 1);
    }

    #[test]
    fn separator_under_a_list_item_quote_or_deep_heading_is_not_setext() {
        for line in [
            "- item",
            "* item",
            "1. item",
            "2) item",
            "123456789. item",
            "> quote",
            "#### Deep",
        ] {
            let content = format!("# P\n\n{line}\n---\n\ntext\n");
            assert_eq!(headings(&content).len(), 1, "{line:?} became a heading");
        }
        // Lines that merely look like markers are still paragraphs.
        for line in [
            "-dash",
            "1.5 release",
            "2024",
            "1234567890. item",
            "*emphasis* title",
        ] {
            let content = format!("# P\n\n{line}\n---\n\ntext\n");
            assert_eq!(headings(&content)[1].1, line);
        }
    }

    #[test]
    fn paragraph_after_a_thematic_break_can_be_underlined() {
        for line in ["***", "___", "* * *", " _ _ _ ", "- - -"] {
            for before in ["", "\n", "foo\n"] {
                let content = format!("# P\n{before}{line}\nbar\n---\n\ntext\n");
                let hs = headings(&content);
                assert_eq!(hs.len(), 2, "{content:?}");
                assert_eq!(hs[1].1, "bar");
            }
            // The break itself is never underlined.
            let content = format!("# P\n{line}\n---\n\ntext\n");
            assert_eq!(headings(&content).len(), 1, "{line:?} became a heading");
        }
        // Not thematic breaks: too short, or mixed characters.
        for line in ["**", "*_*"] {
            assert_eq!(headings(&format!("{line}\n---\n"))[0].1, line);
        }
    }

    #[test]
    fn separator_under_text_glued_to_a_deep_heading_is_not_setext() {
        // End of a crawled page, as found in the Godot 4.7 corpus.
        let content = "# P\n\n#### Run\nLayers are loaded.\n---\n\n# Q\n\nb\n";
        assert_eq!(headings(content).len(), 2);
        assert!(bodies(content)[0].contains("Layers are loaded."));
    }

    #[test]
    fn setext_headings_obey_max_level() {
        let content = "Top\n===\n\na\n\nSub\n---\n\nb\n";
        assert_eq!(parse_sections_with(content, 1).len(), 1);
        assert_eq!(parse_sections_with(content, 2).len(), 2);
    }

    #[test]
    fn very_long_hash_run_is_body() {
        let run = "#".repeat(300);
        assert_eq!(headings(&run)[0].0, 0);
        assert_eq!(bodies(&run), [run.as_str()]);
    }

    #[test]
    fn h4_does_not_split() {
        let content = "# P\n\n#### Deep\n\nstill same section\n";
        assert_eq!(headings(content).len(), 1);
        assert!(bodies(content)[0].contains("#### Deep"));
    }

    #[test]
    fn h3_inherits_h2_breadcrumb_and_bare_headings_are_penalized() {
        let content = "# Page\n\n## Opts\n\n### Solver\n\ns body\n\n### Other\n\no body\n\n## Tail\n\nt body\n";
        let secs = parse_sections(content);
        let find = |name: &str| secs.iter().find(|s| s.heading == name).unwrap();
        assert_eq!(find("Solver").breadcrumb, ["Page", "Opts"]);
        assert_eq!(find("Other").breadcrumb, ["Page", "Opts"]);
        assert_eq!(find("Tail").breadcrumb, ["Page"]);
        // The bare `## Options` heading stays indexed but flagged bodyless.
        assert!(!find("Opts").has_body);
        assert!(find("Solver").has_body);
    }

    #[test]
    fn crlf_and_no_trailing_newline() {
        let content = "# P\r\n\r\nbody line\r\n## Tail";
        let secs = parse_sections(content);
        // The trailing bare heading stays indexed (flagged bodyless).
        assert_eq!(secs.len(), 2);
        assert_eq!(secs[0].heading, "P");
        assert!(secs[0].has_body);
        assert_eq!(secs[1].heading, "Tail");
        assert!(!secs[1].has_body);
        assert!(bodies(content)[0].contains("body line"));
    }

    #[test]
    fn file_without_headings_is_one_preamble_section() {
        let secs = parse_sections("just\nplain text\n");
        assert_eq!(secs.len(), 1);
        assert_eq!(secs[0].level, 0);
    }
}
