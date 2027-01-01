//! The emoji catalogue and its search: `EmojiSearch.js`, `emoji-data.json`.
//!
//! The catalogue is Unicode's emoji 17.0 list (`emoji-data.json`: 3,944 sequences, licence Unicode-3.0), compiled into the plugin.
//! Skin-tone variants are folded into one row ([`fold_skin_tones`]: 3,944 sequences make 1,914 rows), whose glyph is the one of the
//! chosen tone, and a search ([`search`]) is the QML's: every word of the query must be somewhere in the row's name, keywords or
//! glyph, a few aliases stand for a word, and an exact name comes first, then the shorter names.

use std::collections::HashMap;

/// The catalogue file (`data/emoji-data.json`, its licence beside it), as the QML read it.
const DATA: &str = include_str!("../data/emoji-data.json");

/// How many emoji the recents keep.
pub const RECENT_MOST: usize = 32;

/// The words that stand for another (`aliases`).
const ALIASES: [(&str, &str); 12] = [
    ("lol", "laugh"),
    ("happy", "smile"),
    ("sad", "cry"),
    ("love", "heart"),
    ("thanks", "folded hands"),
    ("yes", "thumbs up"),
    ("no", "thumbs down"),
    ("party", "party popper"),
    ("fire", "fire"),
    ("cool", "sunglasses"),
    ("uk", "united kingdom"),
    ("usa", "united states"),
];

/// A row of the catalogue after the folding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The glyph of the first variant (what the row is without a tone).
    pub emoji: String,
    /// The name, without the skin tone.
    pub name: String,
    /// The group (`Smileys & Emotion`).
    pub group: String,
    /// Words that find it.
    pub keywords: String,
    /// The glyph in each skin tone: 0 is none, 1 to 5 light to dark. A tone a row has no sequence for is `None`.
    pub tones: [Option<String>; 6],
    /// Every glyph that folded into this row.
    pub variants: Vec<String>,
    /// What the search matches against, lower-cased once: name, keywords and glyph.
    haystack: String,
    /// The name lower-cased, for the exact match.
    lower_name: String,
    /// The name's length in UTF-16 units, which `String.length` counts.
    name_len: usize,
}

impl Row {
    /// The glyph shown for `tone`: that tone's, else the plain one, else the first.
    pub fn display(&self, tone: usize) -> &str {
        self.tones
            .get(tone)
            .and_then(Option::as_deref)
            .or(self.tones[0].as_deref())
            .unwrap_or(&self.emoji)
    }
}

/// One emoji of a result list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The glyph in the chosen tone.
    pub emoji: String,
    /// The name.
    pub name: String,
}

/// The catalogue.
#[derive(Debug)]
pub struct Catalogue {
    rows: Vec<Row>,
    by_variant: HashMap<String, usize>,
}

/// One sequence as the data file has it.
struct Source {
    emoji: String,
    name: String,
    group: String,
    keywords: String,
}

/// The skin-tone modifier of a glyph, 1 to 5, when every modifier in it is the same one; `Some(0)` for a glyph with none; `None` for a
/// glyph that mixes tones (a couple of two tones, which only the recents reach).
fn tone_of(emoji: &str) -> Option<usize> {
    let mut found = None;
    for c in emoji.chars() {
        if ('\u{1f3fb}'..='\u{1f3ff}').contains(&c) {
            let tone = (c as usize) - 0x1f3fa;
            match found {
                None => found = Some(tone),
                Some(first) if first == tone => {}
                Some(_) => return None,
            }
        }
    }
    Some(found.unwrap_or(0))
}

/// `name` without its skin tone, as the QML's three replacements and the couple rule leave it.
fn fold_name(name: &str) -> String {
    const TONES: [&str; 5] = [
        "medium-light skin tone",
        "medium-dark skin tone",
        "light skin tone",
        "medium skin tone",
        "dark skin tone",
    ];
    // `/(?:medium-light|medium-dark|light|medium|dark) skin tone/g` removes each match.
    let mut stripped = String::with_capacity(name.len());
    let mut rest = name;
    'scan: while let Some(c) = rest.chars().next() {
        for tone in TONES {
            if let Some(after) = rest.strip_prefix(tone) {
                rest = after;
                continue 'scan;
            }
        }
        stripped.push(c);
        rest = &rest[c.len_utf8()..];
    }
    // `/([:,])(?:,|\s)+/g` becomes `$1 `.
    let mut spaced = String::with_capacity(stripped.len());
    let mut chars = stripped.chars().peekable();
    while let Some(c) = chars.next() {
        spaced.push(c);
        if c == ':' || c == ',' {
            let mut run = false;
            while chars
                .next_if(|next| *next == ',' || next.is_whitespace())
                .is_some()
            {
                run = true;
            }
            if run {
                spaced.push(' ');
            }
        }
    }
    // `/[:, ]+$/` is removed.
    let trimmed = spaced.trim_end_matches([':', ',', ' ']);
    // Unicode writes the mixed-tone couples as person sequences.
    for couple in ["kiss", "couple with heart"] {
        if trimmed.strip_prefix(couple) == Some(": person, person") {
            return couple.to_owned();
        }
    }
    trimmed.to_owned()
}

fn sources(text: &str) -> Result<Vec<Source>, String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let rows = value
        .get("emoji")
        .and_then(serde_json::Value::as_array)
        .ok_or("the catalogue has no emoji list")?;
    let field = |row: &serde_json::Value, key: &str| {
        row.get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("a row has no {key}"))
    };
    rows.iter()
        .map(|row| {
            Ok(Source {
                emoji: field(row, "emoji")?,
                name: field(row, "name")?,
                group: field(row, "group")?,
                keywords: field(row, "keywords")?,
            })
        })
        .collect()
}

/// Folds the tone variants of `sources` into one row each (`foldSkinTones`), keeping the order of first appearance.
fn fold(sources: Vec<Source>) -> Vec<Row> {
    let mut order: Vec<Row> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for source in sources {
        let name = fold_name(&source.name);
        let index = *at.entry(name.clone()).or_insert_with(|| {
            order.push(Row {
                emoji: source.emoji.clone(),
                group: source.group.clone(),
                keywords: source.keywords.clone(),
                tones: Default::default(),
                variants: Vec::new(),
                haystack: String::new(),
                lower_name: name.to_lowercase(),
                name_len: name.encode_utf16().count(),
                name: name.clone(),
            });
            order.len() - 1
        });
        let row = &mut order[index];
        row.variants.push(source.emoji.clone());
        if let Some(tone) = tone_of(&source.emoji) {
            row.tones[tone] = Some(source.emoji);
        }
    }
    for row in &mut order {
        // `(row.name + " " + row.keywords + " " + row.emoji).toLocaleLowerCase()`.
        row.haystack = format!("{} {} {}", row.name, row.keywords, row.emoji).to_lowercase();
    }
    order
}

impl Catalogue {
    /// The catalogue compiled into the plugin.
    ///
    /// # Errors
    ///
    /// The data is not what the plugin was built with: it names the row that is wrong.
    pub fn bundled() -> Result<Self, String> {
        Self::from_json(DATA)
    }

    /// A catalogue read from `text` (the data file's format).
    ///
    /// # Errors
    ///
    /// `text` is not a catalogue.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let rows = fold(sources(text)?);
        let mut by_variant = HashMap::new();
        for (index, row) in rows.iter().enumerate() {
            for variant in &row.variants {
                by_variant.insert(variant.clone(), index);
            }
        }
        Ok(Self { rows, by_variant })
    }

    /// How many rows there are.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Whether there is no row.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The rows, folded.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The results of `query` in `group` (`""` for all, `recent`, or a group of the catalogue), with the glyphs in `tone`
    /// (`search`).
    pub fn search(&self, query: &str, group: &str, recent: &[String], tone: usize) -> Vec<Found> {
        let lowered = query.to_lowercase().replace([':', '_'], " ");
        let words: Vec<&str> = lowered.split_whitespace().collect();
        let show = |row: &Row| Found {
            emoji: row.display(tone).to_owned(),
            name: row.name.clone(),
        };
        if words.is_empty() && group == "recent" {
            // Each recent glyph is looked up in the variants of every row, and a row appears once, at its first.
            let mut seen = vec![false; self.rows.len()];
            let mut found = Vec::new();
            for emoji in recent {
                if let Some(&index) = self.by_variant.get(emoji)
                    && !std::mem::replace(&mut seen[index], true)
                {
                    found.push(show(&self.rows[index]));
                }
            }
            return found;
        }
        let aliased = |word: &str| {
            ALIASES
                .iter()
                .find(|(alias, _)| *alias == word)
                .map(|(_, target)| *target)
        };
        let mut hits: Vec<&Row> = self
            .rows
            .iter()
            .filter(|row| {
                (group.is_empty() || group == "recent" || row.group == group)
                    && words.iter().all(|word| {
                        row.haystack.contains(word)
                            || aliased(word).is_some_and(|alias| row.haystack.contains(alias))
                    })
            })
            .collect();
        if !words.is_empty() {
            let exact = words.join(" ");
            // A stable sort: an exact name first, then the shorter ones, then the catalogue's order.
            hits.sort_by(|a, b| {
                (b.lower_name == exact)
                    .cmp(&(a.lower_name == exact))
                    .then(a.name_len.cmp(&b.name_len))
            });
        }
        hits.into_iter().map(show).collect()
    }
}

/// `recent` with `emoji` first, once, and no more than [`RECENT_MOST`] (`remember`).
pub fn remember(recent: &[String], emoji: &str) -> Vec<String> {
    std::iter::once(emoji.to_owned())
        .chain(recent.iter().filter(|value| *value != emoji).cloned())
        .take(RECENT_MOST)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalogue() -> Catalogue {
        Catalogue::bundled().expect("the bundled catalogue loads")
    }

    fn names(found: &[Found]) -> Vec<&str> {
        found.iter().map(|f| f.name.as_str()).collect()
    }

    #[test]
    fn the_catalogue_folds_3944_sequences_into_1914_rows_with_unique_names() {
        let all = sources(DATA).unwrap();
        assert_eq!(all.len(), 3944);
        let catalogue = catalogue();
        assert_eq!(catalogue.len(), 1914);
        let mut seen = std::collections::HashSet::new();
        assert!(catalogue.rows().iter().all(|row| seen.insert(&row.name)));
    }

    #[test]
    fn search_is_case_insensitive_multiword_and_ranks_an_exact_name_first() {
        let catalogue = catalogue();
        assert_eq!(
            catalogue.search("THUMBS UP", "", &[], 0)[0].name,
            "thumbs up"
        );
        assert!(!catalogue.search(":lol:", "", &[], 0).is_empty());
        assert!(
            catalogue
                .search("cat", "Animals & Nature", &[], 0)
                .iter()
                .all(|found| catalogue
                    .rows()
                    .iter()
                    .any(|row| row.name == found.name && row.group == "Animals & Nature"))
        );
        assert!(catalogue.search("notarealemojiword", "", &[], 0).is_empty());
    }

    #[test]
    fn smile_finds_only_the_cat_with_a_wry_smile() {
        // "smiling" does not contain "smile", and the keywords of the smiling faces say "smiling".
        let found = catalogue().search("smile", "", &[], 0);
        assert_eq!(names(&found), ["cat with wry smile"]);
    }

    #[test]
    fn an_alias_stands_for_its_word() {
        let catalogue = catalogue();
        let found = catalogue.search("yes", "", &[], 0);
        assert!(names(&found).contains(&"thumbs up"));
        let found = catalogue.search("thanks", "", &[], 0);
        assert!(names(&found).contains(&"folded hands"));
    }

    #[test]
    fn recents_deduplicate_keep_their_order_and_are_bounded() {
        assert_eq!(
            remember(&["😀".to_owned(), "❤️".to_owned()], "❤️"),
            ["❤️", "😀"]
        );
        let many: Vec<String> = (0..40).map(|i| i.to_string()).collect();
        assert_eq!(remember(&many, "😀").len(), RECENT_MOST);
        let catalogue = catalogue();
        let recent = vec!["missing".to_owned(), "😀".to_owned()];
        assert_eq!(catalogue.search("", "recent", &recent, 0).len(), 1);
    }

    #[test]
    fn skin_tones_collapse_to_one_row_and_the_preference_picks_the_sequence() {
        let catalogue = catalogue();
        for tone in 0..6 {
            let all = catalogue.search("", "", &[], tone);
            assert_eq!(all.len(), 1914);
            let hands = catalogue.search("thumbs up", "", &[], tone);
            assert_eq!(hands.len(), 1, "tone {tone}");
            let want = if tone == 0 {
                "👍".to_owned()
            } else {
                format!("👍{}", char::from_u32(0x1f3fa + tone as u32).unwrap())
            };
            assert_eq!(hands[0].emoji, want);
        }
        assert_eq!(
            catalogue.search("woman technologist", "", &[], 3)[0].emoji,
            "👩🏽‍💻"
        );
        assert_eq!(catalogue.search("handshake", "", &[], 3).len(), 1);
        let recent: Vec<String> = ["👍🏻", "👍🏿", "😀"].map(str::to_owned).to_vec();
        let shown: Vec<String> = catalogue
            .search("", "recent", &recent, 3)
            .into_iter()
            .map(|found| found.emoji)
            .collect();
        assert_eq!(shown, ["👍🏽", "😀"]);
    }

    #[test]
    fn a_name_loses_its_tone_and_the_couples_their_people() {
        assert_eq!(fold_name("baby: medium skin tone"), "baby");
        assert_eq!(
            fold_name("handshake: light skin tone, dark skin tone"),
            "handshake"
        );
        assert_eq!(fold_name("kiss: person, person, light skin tone"), "kiss");
        assert_eq!(
            fold_name("couple with heart: person, person, medium-dark skin tone"),
            "couple with heart"
        );
        assert_eq!(
            fold_name("woman technologist: medium skin tone"),
            "woman technologist"
        );
        assert_eq!(fold_name("grinning face"), "grinning face");
    }

    #[test]
    fn the_glyph_of_a_missing_tone_is_the_plain_one() {
        let catalogue = catalogue();
        let flag = catalogue
            .rows()
            .iter()
            .find(|row| row.group == "Flags")
            .unwrap();
        assert_eq!(flag.display(4), flag.emoji);
    }
}
