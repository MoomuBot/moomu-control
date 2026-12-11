//! How an activity reads: its row (who, what, amount, icon), its filter, and the sentence
//! Moomu's own activity lists use.

use crate::format::{money, num, numf};
use pine_core::{Activity, ActivityKind, Platform};
use serde_json::Value;

/// One sentence, as runs of text that are bold (names) or not, plus small pills and a message.
pub struct Desc {
    pub parts: Vec<(String, bool)>,
    pub pills: Vec<String>,
    pub message: Option<String>,
}

fn tier_label(t: Option<&str>) -> Option<String> {
    Some(
        match t? {
            "1000" => "Tier 1",
            "2000" => "Tier 2",
            "3000" => "Tier 3",
            "prime" => "Prime",
            _ => return None,
        }
        .into(),
    )
}

/// The platform an activity came from. Moomu's older events name none: those are Twitch.
pub fn platform_of(a: &Activity) -> Platform {
    a.provider
        .as_deref()
        .and_then(Platform::from_key)
        .unwrap_or(Platform::Twitch)
}

/// A YouTube Super Sticker, which Moomu passes along as a tip.
fn sticker(a: &Activity) -> bool {
    a.raw_type.to_ascii_lowercase().contains("sticker")
}

pub fn describe(a: &Activity) -> Desc {
    let plat = platform_of(a);
    let name = a
        .display_name
        .clone()
        .or(a.username.clone())
        .unwrap_or_else(|| "Someone".into());
    let n = a.amount;
    let one = n == Some(1.0);
    let tier = tier_label(a.tier.as_deref());
    let mut parts: Vec<(String, bool)> = Vec::new();
    let mut pills = Vec::new();
    let mut message = a.message.clone().filter(|m| !m.trim().is_empty());
    let b = |t: &str, parts: &mut Vec<(String, bool)>| parts.push((t.to_string(), true));
    let t = |s: &str, parts: &mut Vec<(String, bool)>| parts.push((s.to_string(), false));
    let gift_note = |m: &Option<String>| {
        m.as_ref()
            .is_some_and(|m| m.to_lowercase().contains("gift"))
    };
    match a.kind {
        ActivityKind::Follow => {
            b(&name, &mut parts);
            // A YouTube subscriber is what Twitch calls a follower.
            t(if plat == Platform::YouTube { " subscribed" } else { " followed" }, &mut parts);
        }
        ActivityKind::Subscriber if plat == Platform::YouTube => {
            b(&name, &mut parts);
            t(" became a member", &mut parts);
            if let Some(n) = n.filter(|n| *n > 1.0) {
                pills.push(format!("{} months", numf(n)));
            }
        }
        ActivityKind::Subscriber => {
            b(&name, &mut parts);
            let re = n.is_some_and(|n| n > 1.0);
            t(if re { " resubscribed" } else { " subscribed" }, &mut parts);
            pills.extend(tier);
            if re {
                pills.push(format!("{} months", numf(n.unwrap())));
            }
        }
        ActivityKind::GiftedSub => {
            if let Some(s) = &a.sender {
                b(s, &mut parts);
                t(" gifted a sub to ", &mut parts);
                b(&name, &mut parts);
            } else {
                b(&name, &mut parts);
                t(" got a gifted sub", &mut parts);
            }
            pills.extend(tier);
            if gift_note(&message) {
                message = None;
            }
        }
        ActivityKind::CommunityGift => {
            b(&name, &mut parts);
            match n {
                Some(n) => t(
                    &format!(" gifted {} {}", numf(n), if one { "sub" } else { "subs" }),
                    &mut parts,
                ),
                None => t(" gifted subs", &mut parts),
            }
            pills.extend(tier);
            if gift_note(&message) {
                message = None;
            }
        }
        ActivityKind::Cheer if plat == Platform::Kick => {
            b(&name, &mut parts);
            match n {
                Some(n) => t(
                    &format!(" sent {} {}", numf(n), if one { "Kick" } else { "Kicks" }),
                    &mut parts,
                ),
                None => t(" sent Kicks", &mut parts),
            }
        }
        ActivityKind::Tip if plat == Platform::YouTube => {
            b(&name, &mut parts);
            let what = if sticker(a) { "Super Sticker" } else { "Super Chat" };
            match n {
                Some(n) => t(
                    &format!(" sent a {} {what}", money(n, a.currency.as_deref())),
                    &mut parts,
                ),
                None => t(&format!(" sent a {what}"), &mut parts),
            }
        }
        ActivityKind::Cheer => {
            b(&name, &mut parts);
            match n {
                Some(n) => t(
                    &format!(" cheered {} {}", numf(n), if one { "bit" } else { "bits" }),
                    &mut parts,
                ),
                None => t(" cheered", &mut parts),
            }
        }
        ActivityKind::Tip => {
            b(&name, &mut parts);
            match n {
                Some(n) => t(
                    &format!(" tipped {}", money(n, a.currency.as_deref())),
                    &mut parts,
                ),
                None => t(" tipped", &mut parts),
            }
        }
        ActivityKind::Redemption => {
            b(&name, &mut parts);
            t(" redeemed ", &mut parts);
            b(a.redemption.as_deref().unwrap_or("a reward"), &mut parts);
        }
        ActivityKind::Raid | ActivityKind::Host => {
            b(&name, &mut parts);
            let verb = if a.kind == ActivityKind::Raid {
                "raided"
            } else {
                "hosted"
            };
            match n {
                Some(n) => t(
                    &format!(
                        " {verb} with {} {}",
                        numf(n),
                        if one { "viewer" } else { "viewers" }
                    ),
                    &mut parts,
                ),
                None => t(&format!(" {verb}"), &mut parts),
            }
        }
        ActivityKind::Other => return other_words(a),
    }
    Desc {
        parts,
        pills,
        message,
    }
}

fn secs(n: u64) -> String {
    if n < 60 {
        return format!("{n} seconds");
    }
    let (m, r) = (n / 60, n % 60);
    if r > 0 {
        format!("{m}:{r:02}")
    } else {
        format!("{m} {}", if m == 1 { "minute" } else { "minutes" })
    }
}

/// A title or category update: Twitch's, Kick's (its own webhook name or Moomu's), or the
/// one Moomu notes for YouTube.
fn is_info_change(ty: &str) -> bool {
    matches!(
        ty,
        "channel.update" | "livestream.metadata.updated" | "kick.livestream.metadata.updated" | "youtube.channel.update"
    )
}

/// "Twitch, Kick and YouTube".
fn list_of(xs: &[&str]) -> String {
    match xs {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// A stream info change as the feed says it.
pub struct StreamChange {
    /// "Title", "Category", "Title and category" or "Stream info".
    pub subject: String,
    /// The new words: the title, the category, or both.
    pub message: Option<String>,
    /// Every platform the same change was made on, Twitch first.
    pub platforms: Vec<Platform>,
}

/// What changed, from what Moomu worked out (`raw.moomuInfo`), else from the platform's own
/// fields.
pub fn stream_change(a: &Activity) -> StreamChange {
    let null = Value::Null;
    let raw = a.raw.as_ref().unwrap_or(&null);
    let note = &raw["moomuInfo"];
    let s = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let title = s(&note["title"]).or(s(&raw["title"])).or(s(&raw["metadata"]["title"])).unwrap_or_default();
    let category = s(&note["category"])
        .or(s(&raw["category_name"]))
        .or(s(&raw["category"]))
        .or(s(&raw["metadata"]["category"]["name"]))
        .unwrap_or_default();
    let changed: Vec<&str> = note["changed"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|f| matches!(*f, "title" | "category" | "language" | "labels"))
        .collect();
    let words: Vec<&str> = changed.iter().map(|f| if *f == "labels" { "content labels" } else { f }).collect();
    let subject = if words.is_empty() {
        "Stream info".to_string()
    } else {
        let w = list_of(&words);
        let mut c = w.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or(w)
    };
    let mut platforms: Vec<Platform> = note["platforms"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(Platform::from_key)
        .collect();
    if platforms.is_empty() {
        platforms.push(platform_of(a));
    }
    // Platforms that name the same game differently show each name.
    let per: Vec<String> = note["categories"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let p = Platform::from_key(c["platform"].as_str()?)?;
            Some(format!("{} on {}", s(&c["name"])?, p.name()))
        })
        .collect();
    let category = if per.is_empty() { category } else { per.join(", ") };
    let all = changed.is_empty();
    let m: Vec<String> = [
        (all || changed.contains(&"title")).then_some(title),
        (all || changed.contains(&"category")).then_some(category),
    ]
    .into_iter()
    .flatten()
    .filter(|x| !x.is_empty())
    .collect();
    StreamChange { subject, message: (!m.is_empty()).then(|| m.join(" · ")), platforms }
}

/// Words for Twitch events that are not follows, subs and the like, from the payload Moomu
/// passes along.
fn other_words(a: &Activity) -> Desc {
    let null = Value::Null;
    let raw = a.raw.as_ref().unwrap_or(&null);
    let str_ = |k: &str| {
        raw.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let int = |k: &str| raw.get(k).and_then(Value::as_u64);
    let mut parts: Vec<(String, bool)> = Vec::new();
    let mut pills = Vec::new();
    let mut message = a.message.clone().filter(|m| !m.trim().is_empty());
    let b = |t: &str, p: &mut Vec<(String, bool)>| p.push((t.to_string(), true));
    let t = |s: &str, p: &mut Vec<(String, bool)>| p.push((s.to_string(), false));
    let ty = a.raw_type.as_str();
    let ends = |x: &str| ty.ends_with(x);
    let winner = |list: Option<&Value>, id: Option<String>| -> Option<String> {
        let list = list?.as_array()?;
        if let Some(id) = id {
            return list
                .iter()
                .find(|o| o["id"].as_str() == Some(id.as_str()))?["title"]
                .as_str()
                .map(str::to_string);
        }
        let score = |o: &Value| {
            o["votes"]
                .as_f64()
                .or(o["channel_points"].as_f64())
                .unwrap_or(0.0)
        };
        let best = list.iter().max_by(|x, y| score(x).total_cmp(&score(y)))?;
        (score(best) > 0.0)
            .then(|| best["title"].as_str().map(str::to_string))
            .flatten()
    };
    match ty {
        "stream.online" => {
            b("You", &mut parts);
            t(" went live", &mut parts);
        }
        "stream.offline" => {
            b("Stream", &mut parts);
            t(" ended", &mut parts);
        }
        _ if is_info_change(ty) => {
            let c = stream_change(a);
            b(&c.subject, &mut parts);
            t(" changed", &mut parts);
            message = c.message;
            if c.platforms.len() > 1 {
                pills.push(list_of(&c.platforms.iter().map(|p| p.name()).collect::<Vec<_>>()));
            }
        }
        "livestream.status.updated" => {
            if raw["is_live"].as_bool() == Some(false) {
                b("Stream", &mut parts);
                t(" ended", &mut parts);
            } else {
                b("You", &mut parts);
                t(" went live", &mut parts);
            }
        }
        "channel.raid" => {
            b("You", &mut parts);
            t(" raided ", &mut parts);
            b(
                &str_("to_broadcaster_user_name").unwrap_or_else(|| "a channel".into()),
                &mut parts,
            );
            if let Some(n) = a.amount.filter(|n| *n > 0.0) {
                pills.push(format!(
                    "{} {}",
                    numf(n),
                    if n == 1.0 { "viewer" } else { "viewers" }
                ));
            }
        }
        "channel.ad_break.begin" => {
            b("Ad break", &mut parts);
            t(" started", &mut parts);
            if let Some(d) = int("duration_seconds").filter(|d| *d > 0) {
                pills.push(secs(d));
            }
            if raw["is_automatic"].as_bool() == Some(true) {
                pills.push("Automatic".into());
            } else if let Some(r) = str_("requester_user_name") {
                pills.push(format!("Started by {r}"));
            }
        }
        "channel.hype_train.begin" | "channel.hype_train.progress" | "channel.hype_train.end" => {
            b("Hype train", &mut parts);
            t(
                if ends("begin") {
                    " started"
                } else if ends("end") {
                    " ended"
                } else {
                    " is going"
                },
                &mut parts,
            );
            if let Some(l) = int("level").filter(|l| *l > 0) {
                pills.push(format!("Level {}", num(Some(l))));
            }
            if let Some(tot) = int("total").filter(|l| *l > 0) {
                pills.push(format!("{} points", num(Some(tot))));
            }
        }
        "channel.prediction.begin" | "channel.prediction.lock" | "channel.prediction.end" => {
            b("Prediction", &mut parts);
            t(
                if ends("begin") {
                    " started"
                } else if ends("lock") {
                    " locked"
                } else {
                    " ended"
                },
                &mut parts,
            );
            message = str_("title");
            if ends("end") {
                pills.push(
                    match winner(raw.get("outcomes"), str_("winning_outcome_id")) {
                        Some(w) => format!("Won: {w}"),
                        None => "Canceled".into(),
                    },
                );
            }
        }
        "channel.poll.begin" | "channel.poll.end" => {
            b("Poll", &mut parts);
            t(
                if ends("begin") { " started" } else { " ended" },
                &mut parts,
            );
            message = str_("title");
            if ends("end") {
                if let Some(top) = winner(raw.get("choices"), None) {
                    pills.push(format!("Top: {top}"));
                }
            }
        }
        "channel.charity_campaign.donate" => {
            b(
                &str_("user_name")
                    .or(a.display_name.clone())
                    .unwrap_or_else(|| "Someone".into()),
                &mut parts,
            );
            match str_("charity_name") {
                Some(c) => {
                    t(" donated to ", &mut parts);
                    b(&c, &mut parts);
                }
                None => t(" donated to charity", &mut parts),
            }
            let amt = &raw["amount"];
            if let Some(v) = amt["value"].as_f64() {
                let dp = amt["decimal_places"].as_i64().unwrap_or(0) as i32;
                pills.push(money(
                    v / 10f64.powi(dp),
                    amt["currency"].as_str().or(Some("USD")),
                ));
            }
        }
        _ => {
            let words = ty.trim_start_matches("channel.").replace(['.', '_'], " ");
            let words = words.trim();
            let human = if words.is_empty() {
                "Event".to_string()
            } else {
                let mut c = words.chars();
                c.next()
                    .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                    .unwrap_or_default()
            };
            match a.display_name.clone().or(a.username.clone()) {
                Some(n) => {
                    b(&n, &mut parts);
                    t(&format!(" {}", human.to_lowercase()), &mut parts);
                }
                None => b(&human, &mut parts),
            }
        }
    }
    Desc {
        parts,
        pills,
        message,
    }
}

/// The hue of an event's square, by category: blue for live and stream changes, lilac for the
/// community (follows, subs, raids), sun for money and hype, moss for the bot and rewards.
/// Neutral is only for events Moomu Control has no word for yet.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hue {
    /// The colour of the platform the event came from.
    Platform,
    /// Moomu's accent, for what came through Moomu itself (tips).
    Accent,
    Neutral,
}

/// One activity as a row reads: who, what happened, the amount, and its icon. Every row has
/// an icon, so no row shows an empty square.
#[derive(Debug, PartialEq)]
pub struct Row {
    pub who: String,
    pub what: String,
    pub amount: Option<String>,
    pub icon: (&'static str, Hue),
}

/// The filters on All activity, in order, with the icon a kind shows.
pub const FILTERS: &[(&str, &str, Option<&str>)] = &[
    ("all", "All", None),
    ("follow", "Follows", None),
    ("sub", "Subs", Some("sstar")),
    ("bits", "Bits", Some("gem")),
    ("tip", "Tips", Some("dollar")),
    ("raid", "Raids", Some("sraid")),
    ("bot", "Bot", None),
    ("stream", "Stream", None),
];

/// Which filter an activity falls under.
pub fn filter_of(a: &Activity) -> &'static str {
    use ActivityKind::*;
    match a.kind {
        Follow => "follow",
        Subscriber | GiftedSub | CommunityGift => "sub",
        Cheer => "bits",
        Tip => "tip",
        Raid | Host => "raid",
        Redemption => "bot",
        Other => match a.raw_type.as_str() {
            "channel.update" | "channel.raid" | "stream.online" | "stream.offline" => "stream",
            "livestream.metadata.updated" | "livestream.status.updated" => "stream",
            "kick.livestream.metadata.updated" | "youtube.channel.update" => "stream",
            t if t.starts_with("channel.ad_break") => "stream",
            _ => "bot",
        },
    }
}

fn quoted(m: &Option<String>) -> Option<String> {
    m.as_ref()
        .map(|m| m.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|m| !m.is_empty())
        .map(|m| format!("\u{201c}{m}\u{201d}"))
}

fn join(parts: impl IntoIterator<Item = Option<String>>) -> String {
    parts
        .into_iter()
        .flatten()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

pub fn row_of(a: &Activity) -> Row {
    use ActivityKind::*;
    let plat = platform_of(a);
    let yt = plat == Platform::YouTube;
    let name = a
        .display_name
        .clone()
        .or(a.username.clone())
        .unwrap_or_else(|| "Someone".into());
    let n = a.amount.filter(|n| n.is_finite() && *n > 0.0);
    let tier = tier_label(a.tier.as_deref());
    let prime = a.tier.as_deref() == Some("prime");
    let star = ("sstar", Hue::Platform);
    let plural = |n: f64, one: &str, many: &str| {
        format!("{} {}", numf(n), if n == 1.0 { one } else { many })
    };
    let gift_note = |m: &Option<String>| {
        m.as_ref()
            .is_some_and(|m| m.to_lowercase().contains("gift"))
    };
    match a.kind {
        Follow => Row {
            who: name,
            what: if yt { "subscribed" } else { "followed" }.into(),
            amount: None,
            icon: ("sheart", Hue::Platform),
        },
        Subscriber => {
            let months = n.filter(|n| *n > 1.0).map(|n| plural(n, "month", "months"));
            let what = if yt {
                "became a member".to_string()
            } else if prime {
                "subscribed with Prime".to_string()
            } else {
                "subscribed".to_string()
            };
            Row {
                who: name,
                what: join([Some(what), months, quoted(&a.message)]),
                amount: if prime { None } else { tier },
                icon: if prime { ("crown", Hue::Platform) } else { star },
            }
        }
        GiftedSub => {
            let (who, what) = match &a.sender {
                Some(s) if yt => (s.clone(), format!("gifted a membership to {name}")),
                Some(s) => (s.clone(), format!("gifted a sub to {name}")),
                None if yt => (name, "got a gifted membership".to_string()),
                None => (name, "got a gifted sub".to_string()),
            };
            let msg = if gift_note(&a.message) {
                None
            } else {
                quoted(&a.message)
            };
            Row {
                who,
                what: join([Some(what), msg]),
                amount: tier,
                icon: ("sgift", Hue::Platform),
            }
        }
        // One row per gift, under the gifter, however many subs it holds. Twitch sends this
        // once per gift (a single gift too) and a separate sub event for each person who got
        // one; those are hidden, see `hidden`.
        CommunityGift => {
            let msg = if gift_note(&a.message) {
                None
            } else {
                quoted(&a.message)
            };
            let (one_gift, many) = if yt { ("membership", "memberships") } else { ("sub", "subs") };
            let what = match n {
                Some(1.0) => format!("gifted a {one_gift}"),
                Some(n) => format!("gifted {}", plural(n, one_gift, many)),
                None => format!("gifted {many}"),
            };
            Row {
                who: a
                    .display_name
                    .clone()
                    .or(a.username.clone())
                    .or(a.sender.clone())
                    .unwrap_or_else(|| "Anonymous".into()),
                what: join([Some(what), msg]),
                amount: tier,
                icon: ("sgift", Hue::Platform),
            }
        }
        Cheer if plat == Platform::Kick => Row {
            who: name,
            what: join([Some("sent Kicks".into()), quoted(&a.message)]),
            amount: n.map(|n| plural(n, "Kick", "Kicks")),
            icon: ("gem", Hue::Platform),
        },
        Cheer => Row {
            who: name,
            what: join([Some("cheered".into()), quoted(&a.message)]),
            amount: n.map(|n| plural(n, "bit", "bits")),
            icon: ("gem", Hue::Platform),
        },
        Tip => Row {
            who: name,
            what: join([
                Some(
                    match (yt, sticker(a)) {
                        (true, true) => "sent a Super Sticker",
                        (true, false) => "sent a Super Chat",
                        _ => "tipped",
                    }
                    .into(),
                ),
                quoted(&a.message),
            ]),
            amount: n.map(|n| money(n, a.currency.as_deref())),
            // A Super Chat in YouTube red; a tip through Moomu in the accent.
            icon: ("dollar", if yt { Hue::Platform } else { Hue::Accent }),
        },
        Raid | Host => Row {
            who: name,
            what: if a.kind == Raid {
                "raided".into()
            } else {
                "hosted".into()
            },
            amount: n.map(|n| plural(n, "viewer", "viewers")),
            icon: ("sraid", Hue::Platform),
        },
        Redemption => Row {
            who: name,
            what: join([
                Some(format!(
                    "redeemed {}",
                    a.redemption.as_deref().unwrap_or("a reward")
                )),
                quoted(&a.message),
            ]),
            amount: None,
            icon: ("ticket", Hue::Platform),
        },
        Other => {
            let d = other_words(a);
            let who: String = d.parts.iter().map(|p| p.0.as_str()).collect();
            let what = join(std::iter::once(d.message).chain(d.pills.into_iter().map(Some)));
            // One change made on several platforms takes Moomu's own colour.
            let icon = if is_info_change(&a.raw_type) && stream_change(a).platforms.len() > 1 {
                ("spencil", Hue::Accent)
            } else {
                other_icon(&a.raw_type)
            };
            Row {
                who,
                what,
                amount: None,
                icon,
            }
        }
    }
}

/// The icon for an event that is not a follow, sub or the like, by its Twitch type.
fn other_icon(ty: &str) -> (&'static str, Hue) {
    let is = |family: &str| ty == family || ty.starts_with(&format!("{family}."));
    if is("stream.online") || is("stream.offline") || is("livestream.status.updated") {
        ("screen", Hue::Platform)
    } else if is_info_change(ty) || is("channel.update") || is("livestream.metadata.updated") {
        ("spencil", Hue::Platform)
    } else if is("channel.raid") {
        ("sraid", Hue::Platform)
    } else if is("channel.ad_break") {
        ("smega", Hue::Platform)
    } else if is("channel.hype_train") {
        ("sbolt", Hue::Platform)
    } else if is("channel.prediction") {
        ("orb", Hue::Platform)
    } else if is("channel.poll") {
        ("sbars", Hue::Platform)
    } else if is("channel.charity_campaign") {
        ("charity", Hue::Platform)
    } else {
        ("spark", Hue::Neutral)
    }
}

/// Events the feed leaves out: the stream starting or ending, and ad breaks.
pub fn hidden(a: &Activity) -> bool {
    // Each person who got a gifted sub: the gifter's one row already says how many.
    a.kind == ActivityKind::GiftedSub
        || matches!(
            a.raw_type.as_str(),
            "stream.online"
                | "stream.offline"
                | "livestream.status.updated"
                | "channel.ad_break.begin"
                | "channel.ad_break.end"
        )
}

/// Whether an activity passes the All activity filter `show`.
pub fn matches(a: &Activity, show: &str) -> bool {
    !hidden(a) && (show == "all" || filter_of(a) == show)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn act(kind: ActivityKind) -> Activity {
        Activity {
            id: "1".into(),
            kind,
            raw_type: String::new(),
            provider: None,
            created_at: None,
            username: Some("viewer".into()),
            display_name: Some("Viewer".into()),
            avatar: None,
            amount: None,
            currency: None,
            message: None,
            tier: None,
            gifted: false,
            sender: None,
            redemption: None,
            raw: None,
            test: false,
            received_at: None,
        }
    }

    fn sentence(d: &Desc) -> String {
        d.parts.iter().map(|p| p.0.as_str()).collect()
    }

    #[test]
    fn resubs_and_gifts_read_like_moomu() {
        let mut a = act(ActivityKind::Subscriber);
        a.amount = Some(5.0);
        a.tier = Some("1000".into());
        let d = describe(&a);
        assert_eq!(sentence(&d), "Viewer resubscribed");
        assert_eq!(d.pills, vec!["Tier 1".to_string(), "5 months".to_string()]);

        let mut g = act(ActivityKind::GiftedSub);
        g.sender = Some("Gifter".into());
        g.message = Some("Gifter gifted a sub to Viewer".into());
        let d = describe(&g);
        assert_eq!(sentence(&d), "Gifter gifted a sub to Viewer");
        assert!(d.message.is_none());
    }

    #[test]
    fn a_gift_is_one_row_for_the_gifter() {
        // Twitch sends one gift event for the gifter and one sub event per recipient.
        let mut gift = act(ActivityKind::CommunityGift);
        gift.display_name = Some("Gifter".into());
        gift.amount = Some(5.0);
        gift.tier = Some("1000".into());
        gift.message = Some("Gifter gifted 5 subs!".into());
        let r = row_of(&gift);
        assert_eq!(
            (r.who.as_str(), r.what.as_str(), r.amount.as_deref()),
            ("Gifter", "gifted 5 subs", Some("Tier 1"))
        );
        assert!(matches(&gift, "all") && matches(&gift, "sub"));
        for _ in 0..5 {
            let mut got = act(ActivityKind::GiftedSub);
            got.gifted = true;
            assert!(hidden(&got) && !matches(&got, "all") && !matches(&got, "sub"));
        }
        // A single gift reads as one, and an anonymous gifter has a name.
        gift.amount = Some(1.0);
        gift.message = None;
        assert_eq!(row_of(&gift).what, "gifted a sub");
        let mut anon = act(ActivityKind::CommunityGift);
        anon.display_name = None;
        anon.username = None;
        anon.amount = Some(3.0);
        let r = row_of(&anon);
        assert_eq!(
            (r.who.as_str(), r.what.as_str()),
            ("Anonymous", "gifted 3 subs")
        );
    }

    #[test]
    fn predictions_name_the_winner() {
        let mut a = act(ActivityKind::Other);
        a.raw_type = "channel.prediction.end".into();
        a.raw = Some(
            serde_json::json!({"title": "Win?", "winning_outcome_id": "b", "outcomes": [{"id": "a", "title": "Yes"}, {"id": "b", "title": "No"}]}),
        );
        let d = describe(&a);
        assert_eq!(sentence(&d), "Prediction ended");
        assert_eq!(d.pills, vec!["Won: No".to_string()]);
        assert_eq!(d.message.as_deref(), Some("Win?"));
    }
    #[test]
    fn rows_read_like_the_mock() {
        let mut a = act(ActivityKind::Cheer);
        a.amount = Some(500.0);
        a.message = Some("gg".into());
        let r = row_of(&a);
        assert_eq!(
            (r.who.as_str(), r.what.as_str(), r.amount.as_deref()),
            ("Viewer", "cheered · \u{201c}gg\u{201d}", Some("500 bits"))
        );
        assert_eq!(r.icon, ("gem", Hue::Platform));
        assert_eq!(filter_of(&a), "bits");

        let mut s = act(ActivityKind::Subscriber);
        s.tier = Some("prime".into());
        let r = row_of(&s);
        assert_eq!((r.what.as_str(), r.amount), ("subscribed with Prime", None));
        assert_eq!(r.icon.0, "crown");

        let mut u = act(ActivityKind::Other);
        u.raw_type = "channel.update".into();
        u.raw = Some(serde_json::json!({"title": "Late night", "category_name": "Minecraft"}));
        let r = row_of(&u);
        assert_eq!(
            (r.who.as_str(), r.what.as_str()),
            ("Stream info changed", "Late night · Minecraft")
        );
        assert_eq!(filter_of(&u), "stream");
        assert!(matches(&u, "stream") && !matches(&u, "bot") && matches(&u, "all"));

        let mut p = act(ActivityKind::Other);
        p.raw_type = "channel.poll.end".into();
        assert_eq!(filter_of(&p), "bot");
        p.raw_type = "stream.online".into();
        assert!(!matches(&p, "all"));
    }

    #[test]
    fn every_row_has_a_solid_icon() {
        use moomu_look::icons::Icons;
        let kinds = [
            ActivityKind::Follow,
            ActivityKind::Subscriber,
            ActivityKind::GiftedSub,
            ActivityKind::CommunityGift,
            ActivityKind::Cheer,
            ActivityKind::Tip,
            ActivityKind::Redemption,
            ActivityKind::Raid,
            ActivityKind::Host,
            ActivityKind::Other,
        ];
        let types = [
            "",
            "stream.online",
            "stream.offline",
            "channel.update",
            "channel.raid",
            "channel.ad_break.begin",
            "channel.hype_train.begin",
            "channel.hype_train.progress",
            "channel.hype_train.end",
            "channel.prediction.begin",
            "channel.prediction.lock",
            "channel.prediction.end",
            "channel.poll.begin",
            "channel.poll.end",
            "channel.charity_campaign.donate",
            "channel.shoutout.create",
        ];
        for k in kinds {
            for t in types {
                let mut a = act(k);
                a.raw_type = t.into();
                let (name, _) = row_of(&a).icon;
                assert!(
                    Icons::has(name) && Icons::is_solid(name),
                    "{k:?} {t}: {name}"
                );
            }
        }
        let mut f = act(ActivityKind::Follow);
        assert_eq!(row_of(&f).icon, ("sheart", Hue::Platform));
        assert_eq!(
            row_of(&act(ActivityKind::CommunityGift)).icon,
            ("sgift", Hue::Platform)
        );
        f.kind = ActivityKind::Redemption;
        assert_eq!(row_of(&f).icon, ("ticket", Hue::Platform));
        f.kind = ActivityKind::Other;
        f.raw_type = "channel.poll.end".into();
        assert_eq!(row_of(&f).icon, ("sbars", Hue::Platform));
        f.raw_type = "channel.update".into();
        assert_eq!(row_of(&f).icon, ("spencil", Hue::Platform));
        // A type with no icon of its own still gets the neutral spark, never a blank square.
        f.raw_type = "channel.goal.begin".into();
        assert_eq!(row_of(&f).icon, ("spark", Hue::Neutral));
        // A look-alike prefix is not the poll family.
        f.raw_type = "channel.pollster".into();
        assert_eq!(row_of(&f).icon.0, "spark");
    }

    #[test]
    fn kick_and_youtube_use_their_own_words() {
        let mut kicks = act(ActivityKind::Cheer);
        kicks.provider = Some("kick".into());
        kicks.amount = Some(100.0);
        let r = row_of(&kicks);
        assert_eq!((r.what.as_str(), r.amount.as_deref()), ("sent Kicks", Some("100 Kicks")));
        assert_eq!(sentence(&describe(&kicks)), "Viewer sent 100 Kicks");
        assert_eq!(filter_of(&kicks), "bits");

        let mut sc = act(ActivityKind::Tip);
        sc.provider = Some("youtube".into());
        sc.amount = Some(5.0);
        sc.currency = Some("USD".into());
        assert_eq!(row_of(&sc).what, "sent a Super Chat");
        sc.raw_type = "superStickerEvent".into();
        assert_eq!(row_of(&sc).what, "sent a Super Sticker");

        let mut sub = act(ActivityKind::Follow);
        sub.provider = Some("youtube".into());
        assert_eq!(row_of(&sub).what, "subscribed");
        sub.kind = ActivityKind::Subscriber;
        assert_eq!(row_of(&sub).what, "became a member");
        sub.kind = ActivityKind::CommunityGift;
        sub.amount = Some(5.0);
        assert_eq!(row_of(&sub).what, "gifted 5 memberships");

        // Twitch, named or not, reads as before.
        let mut bits = act(ActivityKind::Cheer);
        bits.amount = Some(100.0);
        assert_eq!(row_of(&bits).amount.as_deref(), Some("100 bits"));
        bits.provider = Some("twitch".into());
        assert_eq!(row_of(&bits).what, "cheered");
    }

    #[test]
    fn one_title_change_on_several_platforms_reads_as_one_row() {
        let mut a = act(ActivityKind::Other);
        a.provider = Some("twitch".into());
        a.raw_type = "channel.update".into();
        a.raw = Some(serde_json::json!({"title": "Late night", "category_name": "Minecraft",
            "moomuInfo": {"changed": ["title"], "title": "Late night", "category": "Minecraft",
                          "platforms": ["twitch", "kick", "youtube"]}}));
        let r = row_of(&a);
        assert_eq!((r.who.as_str(), r.what.as_str()), ("Title changed", "Late night · Twitch, Kick and YouTube"));
        assert_eq!(r.icon, ("spencil", Hue::Accent));
        a.raw = Some(serde_json::json!({"moomuInfo": {"changed": ["title", "category"], "title": "Hi",
            "category": "Just Chatting", "platforms": ["kick"]}}));
        a.raw_type = "kick.livestream.metadata.updated".into();
        let r = row_of(&a);
        assert_eq!((r.who.as_str(), r.what.as_str()), ("Title and category changed", "Hi · Just Chatting"));
        assert_eq!(filter_of(&a), "stream");
    }

    #[test]
    fn kick_stream_events_read_as_stream_events() {
        let mut a = act(ActivityKind::Other);
        a.provider = Some("kick".into());
        a.raw_type = "livestream.metadata.updated".into();
        a.raw = Some(serde_json::json!({"metadata": {"title": "New title", "category": {"name": "Chess"}}}));
        let r = row_of(&a);
        assert_eq!((r.who.as_str(), r.what.as_str()), ("Stream info changed", "New title · Chess"));
        assert_eq!(r.icon, ("spencil", Hue::Platform));
        assert_eq!(filter_of(&a), "stream");
        a.raw_type = "livestream.status.updated".into();
        assert!(hidden(&a));
    }
}
