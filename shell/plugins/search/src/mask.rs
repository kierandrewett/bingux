//! Which characters of a result matched the query, and a path cut down to fit round them (`SearchResult.qml:88-246`).
//!
//! The mask repeats the daemon's lexical rules for presentation only: the query is trimmed and a leading `?` dropped; quoted
//! words are literal; `-word` exclusions, `OR`, `AND` and `filetype:` or `ext:` words are skipped; other words match as
//! substrings, else as an ordered run of their characters that spans at most twice the word. Operators and exclusions never
//! become highlighted text.

use bingux_ui::desktop::MarqueeRun;

/// One word of the query.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Term {
    value: Vec<char>,
    exact: bool,
}

fn lower(text: &str) -> Vec<char> {
    // A character at a time, so the lowered text has the length of the text and the mask indexes both.
    text.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

/// The query without its surrounding space and a leading `?` (`queryTerms`, `matchMask`).
fn clean(query: &str) -> Vec<char> {
    let trimmed = query.trim();
    let trimmed = trimmed.strip_prefix('?').map_or(trimmed, str::trim_start);
    trimmed.chars().collect()
}

fn terms(query: &str) -> Vec<Term> {
    let input = clean(query);
    let mut terms = Vec::new();
    let mut i = 0;
    while i < input.len() {
        if input[i].is_whitespace() {
            i += 1;
            continue;
        }
        let excluded = input[i] == '-' && i + 1 < input.len() && !input[i + 1].is_whitespace();
        if excluded {
            i += 1;
        }
        let mut quoted = input.get(i) == Some(&'"');
        let mut exact = quoted;
        let mut value: Vec<char> = if quoted {
            Vec::new()
        } else {
            input.get(i).copied().into_iter().collect()
        };
        i += 1;
        while i < input.len() && (quoted || !input[i].is_whitespace()) {
            let next = input[i];
            i += 1;
            if next == '\\' && matches!(input.get(i), Some('"' | '\\')) {
                value.push(input[i]);
                i += 1;
            } else if next == '"' {
                quoted = !quoted;
                exact = true;
            } else {
                value.push(next);
            }
        }
        let text: String = value.iter().collect();
        let operator = !exact
            && (text == "OR"
                || text == "AND"
                || text.to_lowercase().starts_with("filetype:")
                || text.to_lowercase().starts_with("ext:"));
        if value.is_empty() || excluded || operator {
            continue;
        }
        terms.push(Term {
            value: lower(&text),
            exact,
        });
    }
    terms
}

fn find(haystack: &[char], needle: &[char], from: usize) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    (from..=haystack.len() - needle.len()).find(|&at| haystack[at..at + needle.len()] == *needle)
}

/// Which characters of `text` the `query` matched.
pub fn mask(text: &str, query: &str) -> Vec<bool> {
    let characters: Vec<char> = text.chars().collect();
    let mut marked = vec![false; characters.len()];
    if clean(query).is_empty() {
        return marked;
    }
    let lowered = lower(text);
    for term in terms(query) {
        let word = &term.value;
        if let Some(mut start) = find(&lowered, word, 0) {
            loop {
                for flag in &mut marked[start..start + word.len()] {
                    *flag = true;
                }
                match find(&lowered, word, start + word.len()) {
                    Some(next) => start = next,
                    None => break,
                }
            }
        } else if !term.exact {
            // The ordered characters of a fuzzy application search.
            let mut positions = Vec::new();
            let mut cursor = 0;
            for character in word {
                let Some(position) = (cursor..lowered.len()).find(|&at| lowered[at] == *character)
                else {
                    break;
                };
                positions.push(position);
                cursor = position + 1;
            }
            if positions.len() == word.len()
                && positions
                    .last()
                    .zip(positions.first())
                    .is_some_and(|(last, first)| last - first + 1 - word.len() <= word.len() * 2)
            {
                for position in positions {
                    marked[position] = true;
                }
            }
        }
    }
    marked
}

/// A character that may be taken out of a path, and how soon.
struct Removal {
    /// 1 for the directory, 2 for the file name, 3 for the root slash: the lowest goes first.
    priority: usize,
    /// How far from the ends of its part: the middle of a part goes before its ends.
    distance: usize,
    index: usize,
}

/// `text` as runs: each stretch of matched characters is one run in the accent, the rest plain.
pub fn runs(text: &str, marked: &[bool]) -> Vec<MarqueeRun> {
    let mut runs: Vec<MarqueeRun> = Vec::new();
    for (character, flag) in text.chars().zip(marked.iter().copied()) {
        match runs.last_mut() {
            Some(last) if last.accent == flag => last.text.push(character),
            _ => runs.push(MarqueeRun {
                text: character.to_string(),
                accent: flag,
            }),
        }
    }
    runs
}

/// The title or subtitle as runs, matches marked.
pub fn highlighted(text: &str, query: &str) -> Vec<MarqueeRun> {
    runs(text, &mask(text, query))
}

/// A path cut down to `available` wide, as `measure` reads the width of runs: unmatched characters go first, the filename's
/// middle, then the rest of the filename, the directory, and last the root's slash; each stretch taken out is one `…`. A
/// matched character is never taken out. Returns the runs of what is left.
pub fn compact_path(
    path: &str,
    query: &str,
    available: f32,
    measure: &dyn Fn(&[MarqueeRun]) -> f32,
) -> Vec<MarqueeRun> {
    let characters: Vec<char> = path.chars().collect();
    let marked = mask(path, query);
    let base = characters
        .iter()
        .rposition(|c| *c == '/')
        .map_or(0, |at| at + 1);
    let render = |kept: &[bool]| -> Vec<MarqueeRun> {
        let mut plain = String::new();
        let mut marks = Vec::new();
        let mut omitted = false;
        for (index, character) in characters.iter().enumerate() {
            if kept[index] {
                plain.push(*character);
                marks.push(marked[index]);
                omitted = false;
            } else {
                if !omitted {
                    plain.push('…');
                    marks.push(false);
                }
                omitted = true;
            }
        }
        runs(&plain, &marks)
    };
    let mut kept = vec![true; characters.len()];
    let whole = render(&kept);
    if measure(&whole) <= available {
        return whole;
    }
    // The filename and the root slash stay longest; inside the filename the middle goes before the start and the end.
    let mut removable: Vec<Removal> = (0..characters.len())
        .filter(|&i| !marked[i])
        .map(|i| {
            let priority = if i == 0 {
                3
            } else if i >= base {
                2
            } else {
                1
            };
            let distance = if i >= base {
                (i - base).min(characters.len() - 1 - i)
            } else {
                i.min(base.saturating_sub(1).saturating_sub(i))
            };
            Removal {
                priority,
                distance,
                index: i,
            }
        })
        .collect();
    removable.sort_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then(b.distance.cmp(&a.distance))
            .then(a.index.cmp(&b.index))
    });
    // The width only falls as more is taken out, so the fewest removals that fit are found by halving.
    let render_without = |count: usize| -> Vec<MarqueeRun> {
        let mut kept = vec![true; characters.len()];
        for removal in &removable[..count] {
            kept[removal.index] = false;
        }
        render(&kept)
    };
    let (mut low, mut high) = (1, removable.len());
    if removable.is_empty() {
        return whole;
    }
    if measure(&render_without(high)) > available {
        return render_without(high);
    }
    while low < high {
        let middle = (low + high) / 2;
        if measure(&render_without(middle)) <= available {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    render_without(low)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(runs: &[MarqueeRun]) -> String {
        runs.iter().map(|run| run.text.as_str()).collect()
    }

    fn accented(runs: &[MarqueeRun]) -> Vec<&str> {
        runs.iter()
            .filter(|run| run.accent)
            .map(|run| run.text.as_str())
            .collect()
    }

    #[test]
    fn a_word_marks_every_substring_match() {
        let runs = highlighted("Files, more files", "fi");
        assert_eq!(accented(&runs), vec!["Fi", "fi"]);
        assert_eq!(text_of(&runs), "Files, more files");
    }

    #[test]
    fn a_word_that_is_not_a_substring_marks_its_characters_in_order() {
        let runs = highlighted("Firefox", "frx");
        assert_eq!(accented(&runs), vec!["F", "r", "x"]);
    }

    #[test]
    fn a_fuzzy_run_may_span_at_most_twice_the_word() {
        // `abc` spread over 12 characters is further than 2 x 3.
        assert!(accented(&highlighted("a-----------bc", "abc")).is_empty());
    }

    #[test]
    fn operators_exclusions_and_a_leading_question_mark_are_not_matched() {
        assert!(accented(&highlighted("Orange and", "OR AND")).is_empty());
        assert!(accented(&highlighted("report.txt", "filetype:txt")).is_empty());
        assert!(accented(&highlighted("report.txt", "-report")).is_empty());
        assert_eq!(accented(&highlighted("report", "? rep")), vec!["rep"]);
    }

    #[test]
    fn a_quoted_word_is_literal() {
        assert_eq!(
            accented(&highlighted("Fire fox", "\"fire f\"")),
            vec!["Fire f"]
        );
        // Literal means no fuzzy fallback.
        assert!(accented(&highlighted("Firefox", "\"frx\"")).is_empty());
    }

    #[test]
    fn a_path_that_fits_is_left_alone() {
        let runs = compact_path("/home/a/notes.txt", "notes", 1000.0, &|runs| {
            text_of(runs).chars().count() as f32
        });
        assert_eq!(text_of(&runs), "/home/a/notes.txt");
        assert_eq!(accented(&runs), vec!["notes"]);
    }

    #[test]
    fn a_long_path_loses_its_unmatched_characters_and_keeps_its_matches_and_its_name() {
        let path = "/home/user/Documents/Projects/travel/itinerary-final.txt";
        let width = |runs: &[MarqueeRun]| text_of(runs).chars().count() as f32;
        let runs = compact_path(path, "travel", 36.0, &width);
        let shown = text_of(&runs);
        assert!(width(&runs) <= 36.0, "{shown}");
        assert!(shown.contains('…'), "{shown}");
        assert_eq!(accented(&runs), vec!["travel"], "{shown}");
        assert!(shown.starts_with('/'), "the root slash goes last: {shown}");
    }

    #[test]
    fn a_path_is_never_cut_below_its_matches() {
        let width = |runs: &[MarqueeRun]| text_of(runs).chars().count() as f32;
        let runs = compact_path("/a/travel/x.txt", "travel", 1.0, &width);
        assert!(accented(&runs).contains(&"travel"));
    }
}
