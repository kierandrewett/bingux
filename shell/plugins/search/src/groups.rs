//! How results are grouped, named and ordered (`SearchGroups.js`).

use crate::protocol::{Kind, SearchResult};

/// The group a result is listed under.
pub fn key(result: &SearchResult) -> String {
    if matches!(
        result.provider_id.as_str(),
        "web" | "web-suggestions" | "web-shortcuts"
    ) {
        return "web".to_owned();
    }
    match result.kind {
        Kind::Application => "applications".to_owned(),
        Kind::File | Kind::Folder => "files".to_owned(),
        Kind::Calculation => "calculation".to_owned(),
        Kind::Weather => "weather".to_owned(),
        Kind::Chat => "ai".to_owned(),
        Kind::Command => "commands".to_owned(),
        Kind::Database | Kind::Action => result.provider_id.clone(),
    }
}

/// The header of a group: a known name, or the id with each word capitalised.
pub fn label(group: &str) -> String {
    match group {
        "applications" => "Applications".to_owned(),
        "files" => "Files".to_owned(),
        "web" => "Web".to_owned(),
        "calculation" => "Calculator".to_owned(),
        "weather" => "Weather".to_owned(),
        "ai" => "Assistant".to_owned(),
        "commands" => "Commands".to_owned(),
        other => title_case(other),
    }
}

/// "web-shortcuts" as "Web Shortcuts".
pub fn title_case(id: &str) -> String {
    id.split('-')
        .map(|word| {
            let mut characters = word.chars();
            match characters.next() {
                Some(first) => first.to_uppercase().chain(characters).collect(),
                None => String::new(),
            }
        })
        .collect::<Vec<String>>()
        .join(" ")
}

/// The results in the order the list shows them: commands, calculation, weather, ai, applications, files, other groups by
/// name, web last. Inside a group the order they came in stays.
pub fn ordered(results: &[SearchResult]) -> Vec<SearchResult> {
    const ORDER: [&str; 6] = [
        "commands",
        "calculation",
        "weather",
        "ai",
        "applications",
        "files",
    ];
    let rank = |group: &str| -> usize {
        if group == "web" {
            100
        } else {
            ORDER.iter().position(|name| *name == group).unwrap_or(50)
        }
    };
    let mut keyed: Vec<(usize, String, &SearchResult)> = results
        .iter()
        .enumerate()
        .map(|(index, result)| (index, key(result), result))
        .collect();
    keyed.sort_by(|left, right| {
        if left.1 == right.1 {
            left.0.cmp(&right.0)
        } else {
            rank(&left.1)
                .cmp(&rank(&right.1))
                .then_with(|| left.1.cmp(&right.1))
        }
    });
    keyed
        .into_iter()
        .map(|(_, _, result)| result.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(id: &str, provider: &str, kind: Kind) -> SearchResult {
        SearchResult {
            result_id: id.to_owned(),
            desktop_id: None,
            provider_id: provider.to_owned(),
            kind,
            title: id.to_owned(),
            subtitle: String::new(),
            icon: String::new(),
            score: 0.5,
        }
    }

    #[test]
    fn web_providers_are_one_group_and_kinds_decide_the_rest() {
        assert_eq!(key(&result("a", "web-shortcuts", Kind::Action)), "web");
        assert_eq!(key(&result("a", "files", Kind::Folder)), "files");
        assert_eq!(
            key(&result("a", "conversions", Kind::Calculation)),
            "calculation"
        );
        assert_eq!(key(&result("a", "notes-app", Kind::Action)), "notes-app");
    }

    #[test]
    fn groups_are_named_and_unknown_ones_are_title_cased() {
        assert_eq!(label("calculation"), "Calculator");
        assert_eq!(label("ai"), "Assistant");
        assert_eq!(label("notes-app"), "Notes App");
    }

    #[test]
    fn groups_go_in_their_fixed_order_with_web_last_and_keep_their_own_order() {
        let input = vec![
            result("w", "web", Kind::Action),
            result("f1", "files", Kind::File),
            result("a1", "applications", Kind::Application),
            result("x", "zeta", Kind::Action),
            result("c", "calc", Kind::Calculation),
            result("a2", "applications", Kind::Application),
            result("f2", "files", Kind::File),
            result("m", "alpha", Kind::Action),
        ];
        let ids: Vec<String> = ordered(&input).into_iter().map(|r| r.result_id).collect();
        assert_eq!(ids, ["c", "a1", "a2", "f1", "f2", "m", "x", "w"]);
    }
}
