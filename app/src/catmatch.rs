//! One category across platforms. Twitch, Kick and YouTube each keep their own list, so the
//! same game can have three ids, and some categories exist on one platform only. This matches
//! them by name, and finds the closest stand-in where a platform has no exact match.
//!
//! Plain functions over the lists the platforms return, so they can be tested without a
//! network.

use pine_core::twitch::Category;
use pine_core::Platform;

/// A name as it is compared: lower case, "&" read as "and", and only letters and digits, so
/// "Counter-Strike 2" and "Counter Strike 2" or "Food & Drink" and "Food and Drink" match.
pub fn norm(name: &str) -> String {
    name.to_lowercase()
        .replace('&', "and")
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// The words of a name, for a rough overlap between two names.
fn words(name: &str) -> Vec<String> {
    const SMALL: [&str; 5] = ["the", "of", "and", "a", "an"];
    name.to_lowercase()
        .replace('&', " and ")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !SMALL.contains(w))
        .map(str::to_string)
        .collect()
}

/// How alike two names are, from 0 to 1. 1 only for the same name.
pub fn likeness(a: &str, b: &str) -> f32 {
    let (na, nb) = (norm(a), norm(b));
    if na.is_empty() || nb.is_empty() {
        return 0.0;
    }
    if na == nb {
        return 1.0;
    }
    let mut score = 0.0f32;
    // One name starts the other ("Counter-Strike" and "Counter-Strike 2").
    if na.starts_with(&nb) || nb.starts_with(&na) {
        let (s, l) = (
            na.chars().count().min(nb.chars().count()),
            na.chars().count().max(nb.chars().count()),
        );
        score = 0.5 + 0.4 * s as f32 / l as f32;
    }
    let (wa, wb) = (words(a), words(b));
    if !wa.is_empty() && !wb.is_empty() {
        let both = wa.iter().filter(|w| wb.contains(w)).count() as f32;
        let all = (wa.len() + wb.len()) as f32 - both;
        score = score.max(0.9 * both / all);
    }
    score
}

/// The closest category to `name` in `list`, and whether it is the same name. Nothing when
/// none is close enough to suggest.
pub fn closest<'a>(name: &str, list: &'a [Category]) -> Option<(&'a Category, bool)> {
    let mut best: Option<(&Category, f32)> = None;
    for c in list {
        let s = likeness(name, &c.name);
        if s >= 1.0 {
            return Some((c, true));
        }
        if s >= 0.5 && best.is_none_or(|(_, b)| s > b) {
            best = Some((c, s));
        }
    }
    best.map(|(c, _)| (c, false))
}

/// Shorter names to search for when a category is missing on a platform: the series before a
/// subtitle ("Hollow Knight" for "Hollow Knight: Silksong"), then its first two words.
pub fn shorter(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |q: &str| {
        let q = q.trim();
        if q.chars().count() >= 3 && norm(q) != norm(name) && !out.iter().any(|o| norm(o) == norm(q)) {
            out.push(q.to_string());
        }
    };
    if let Some(i) = name.find([':', '(', '|']).or_else(|| name.find(" - ")) {
        add(&name[..i]);
    }
    let two: Vec<&str> = name.split_whitespace().take(2).collect();
    if name.split_whitespace().count() > 2 {
        add(&two.join(" "));
    }
    out
}

/// One row of the category list: a name, and that category on each platform that has it.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub name: String,
    pub on: Vec<(Platform, Category)>,
}

impl Row {
    pub fn get(&self, p: Platform) -> Option<&Category> {
        self.on.iter().find(|(q, _)| *q == p).map(|(_, c)| c)
    }
}

/// Merges each platform's search results into rows of one category each. Results are taken
/// in turn, best first from every platform, in `order`; the same name on two platforms is one
/// row. A name that is exactly what was typed comes first. At most `max` rows.
pub fn merge(
    order: &[Platform],
    results: &[(Platform, Vec<Category>)],
    query: &str,
    max: usize,
) -> Vec<Row> {
    let mut rows: Vec<(String, Row)> = Vec::new();
    let longest = results.iter().map(|(_, r)| r.len()).max().unwrap_or(0);
    for rank in 0..longest {
        for p in order {
            let Some(c) = results
                .iter()
                .find(|(q, _)| q == p)
                .and_then(|(_, r)| r.get(rank))
            else {
                continue;
            };
            let key = norm(&c.name);
            if key.is_empty() {
                continue;
            }
            match rows.iter_mut().find(|(k, _)| *k == key) {
                Some((_, row)) => {
                    if row.get(*p).is_none() {
                        row.on.push((*p, c.clone()));
                    }
                }
                None => rows.push((
                    key,
                    Row {
                        name: c.name.clone(),
                        on: vec![(*p, c.clone())],
                    },
                )),
            }
        }
    }
    let q = norm(query);
    // Stable: the typed name first, everything else keeps its turn.
    rows.sort_by_key(|(k, _)| *k != q);
    for (_, row) in rows.iter_mut() {
        row.on
            .sort_by_key(|(p, _)| order.iter().position(|o| o == p).unwrap_or(usize::MAX));
    }
    rows.into_iter().take(max).map(|(_, r)| r).collect()
}

/// YouTube files every stream under one of a short, fixed list of kinds. The kind that fits a
/// Twitch or Kick category: games are Gaming, the rest by what they are about.
pub fn youtube_kind(name: &str) -> &'static str {
    let n = norm(name);
    match n.as_str() {
        "justchatting" | "irl" | "chatting" | "poolshottubsandbeaches" => "People & Blogs",
        "talkshowsandpodcasts"
        | "asmr"
        | "specialevents"
        | "alwayson"
        | "virtualcasino"
        | "slotsandcasino"
        | "slots" => "Entertainment",
        "sports" | "fitnessandhealth" => "Sports",
        "scienceandtechnology" | "softwareandgamedevelopment" => "Science & Technology",
        "art" | "makersandcrafting" | "foodanddrink" | "beautyandbodyart" => "Howto & Style",
        "travelandoutdoors" => "Travel & Events",
        "politics" => "News & Politics",
        "animalsaquariumsandzoos" => "Pets & Animals",
        "education" => "Education",
        _ if n.contains("music") || n == "djs" => "Music",
        _ => "Gaming",
    }
}

/// What to look for on Twitch or Kick for one of YouTube's kinds. Nothing for Gaming: no one
/// game stands for it.
pub fn from_youtube(name: &str) -> Option<&'static str> {
    Some(match norm(name).as_str() {
        "peopleandblogs" | "entertainment" | "comedy" => "Just Chatting",
        "music" => "Music",
        "sports" => "Sports",
        "scienceandtechnology" | "education" => "Science & Technology",
        "howtoandstyle" => "Makers & Crafting",
        "travelandevents" => "Travel & Outdoors",
        "newsandpolitics" => "Politics",
        "petsandanimals" => "Animals, Aquariums, and Zoos",
        _ => return None,
    })
}

/// "Twitch", "Twitch and Kick", "Twitch, Kick and YouTube".
pub fn names(ps: &[Platform]) -> String {
    let n: Vec<&str> = ps.iter().map(|p| p.name()).collect();
    match n.len() {
        0 => String::new(),
        1 => n[0].to_string(),
        k => format!("{} and {}", n[..k - 1].join(", "), n[k - 1]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cat(id: &str, name: &str) -> Category {
        Category {
            id: id.into(),
            name: name.into(),
            box_art_url: String::new(),
        }
    }

    #[test]
    fn names_match_across_spelling() {
        assert_eq!(norm("Counter-Strike 2"), norm("Counter Strike 2"));
        assert_eq!(norm("Food & Drink"), norm("Food and Drink"));
        assert_eq!(norm("Pokémon Legends: Z-A"), "pokémonlegendsza");
        assert_eq!(likeness("Minecraft", "minecraft"), 1.0);
        assert!(likeness("Counter-Strike", "Counter-Strike 2") > 0.5);
        assert!(likeness("Minecraft", "Fortnite") < 0.5);
    }

    #[test]
    fn shorter_names_find_the_series() {
        assert_eq!(shorter("Hollow Knight: Silksong"), ["Hollow Knight"]);
        assert_eq!(shorter("Call of Duty: Black Ops 7"), ["Call of Duty", "Call of"]);
        assert_eq!(shorter("Minecraft"), Vec::<String>::new());
        assert_eq!(shorter("Grand Theft Auto V"), ["Grand Theft"]);
    }

    #[test]
    fn closest_prefers_the_same_name() {
        let list = vec![
            cat("1", "Minecraft Dungeons"),
            cat("2", "Minecraft"),
            cat("3", "Terraria"),
        ];
        assert_eq!(
            closest("Minecraft", &list).map(|(c, e)| (c.id.as_str(), e)),
            Some(("2", true))
        );
        let list = vec![cat("1", "Minecraft Dungeons"), cat("3", "Terraria")];
        assert_eq!(
            closest("Minecraft", &list).map(|(c, e)| (c.id.as_str(), e)),
            Some(("1", false))
        );
        assert_eq!(closest("Valorant", &list), None);
    }

    #[test]
    fn merge_joins_the_same_category() {
        let tw = vec![cat("27471", "Minecraft"), cat("9", "Minecraft Dungeons")];
        let kick = vec![cat("5", "Minecraft"), cat("6", "Minecraft Legends")];
        let rows = merge(
            &[Platform::Twitch, Platform::Kick],
            &[(Platform::Kick, kick), (Platform::Twitch, tw)],
            "mine",
            5,
        );
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].name, "Minecraft");
        assert_eq!(rows[0].get(Platform::Twitch).unwrap().id, "27471");
        assert_eq!(rows[0].get(Platform::Kick).unwrap().id, "5");
        assert_eq!(rows[1].name, "Minecraft Dungeons");
        assert!(rows[1].get(Platform::Kick).is_none());
        assert_eq!(rows[2].name, "Minecraft Legends");
    }

    #[test]
    fn merge_puts_the_typed_name_first() {
        let tw = vec![cat("1", "Just Dance"), cat("2", "Just Chatting")];
        let kick = vec![cat("3", "Just Chatting")];
        let rows = merge(
            &[Platform::Twitch, Platform::Kick],
            &[(Platform::Twitch, tw), (Platform::Kick, kick)],
            "just chatting",
            5,
        );
        assert_eq!(rows[0].name, "Just Chatting");
        assert_eq!(rows[0].on.len(), 2);
        assert_eq!(rows[1].name, "Just Dance");
    }

    #[test]
    fn youtube_kinds() {
        assert_eq!(youtube_kind("Minecraft"), "Gaming");
        assert_eq!(youtube_kind("Just Chatting"), "People & Blogs");
        assert_eq!(youtube_kind("Music"), "Music");
        assert_eq!(youtube_kind("Food & Drink"), "Howto & Style");
        assert_eq!(
            youtube_kind("Software and Game Development"),
            "Science & Technology"
        );
        assert_eq!(from_youtube("People & Blogs"), Some("Just Chatting"));
        assert_eq!(from_youtube("Gaming"), None);
    }

    #[test]
    fn platform_lists_read_naturally() {
        assert_eq!(names(&[Platform::Twitch]), "Twitch");
        assert_eq!(
            names(&[Platform::Twitch, Platform::Kick]),
            "Twitch and Kick"
        );
        assert_eq!(names(&Platform::ALL), "Twitch, Kick and YouTube");
    }
}
