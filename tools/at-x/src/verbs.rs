//! The two verbs: the table, and the draw over it.
//!
//! Neither verb decides who is eligible to win. `replies` prints what was said, in the order it
//! was said; `draw` picks from that pool with an arithmetic that the printed seed reproduces.
//! For a competition, following the organiser and having an answer nobody used first are facts a
//! reader confirms against the table — a tool that guessed them would be inventing the result.

use std::collections::HashSet;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::contract::{self, Fail, Outcome, Report};
use crate::fxtwitter::{self, Conversation, Status};

pub struct RepliesOptions {
    /// Include statuses that are not direct replies: replies to replies, and the post's own thread.
    pub all: bool,
    pub json: bool,
}

pub struct DrawOptions {
    /// Draw from every status in the thread rather than from direct replies only.
    pub all: bool,
    pub winners: usize,
    /// Reuse a previous draw. Printed either way, so a result is reproducible.
    pub seed: Option<String>,
    /// Authors to drop, as `@handle`, `handle`, or a comma-separated list.
    pub exclude: Vec<String>,
    /// Keep each author's earliest entry instead of every status they posted.
    pub one_per_author: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    /// 1-based position in the table as printed.
    pub n: usize,
    pub status_id: String,
    pub author: String,
    pub name: String,
    pub time: String,
    pub created_timestamp: i64,
    /// Whether this status answers the post directly.
    pub direct: bool,
    /// Replies this status itself received.
    pub replies: i64,
    pub text: String,
}

#[derive(Serialize)]
struct PostJson {
    id: String,
    url: String,
    author: String,
    text: String,
    time: String,
    replies: i64,
}

#[derive(Serialize)]
struct RepliesJson {
    post: Option<PostJson>,
    pages: usize,
    collected: usize,
    direct: usize,
    other: usize,
    stopped: &'static str,
    entries: Vec<Entry>,
}

pub fn replies(id: &str, options: &RepliesOptions) -> Result<Outcome, Fail> {
    let conversation = fxtwitter::fetch(id)?;
    let post = conversation
        .root
        .as_ref()
        .ok_or_else(|| Fail::environment("FxTwitter returned no post for that id"))?;

    let all: Vec<Entry> = conversation
        .statuses
        .iter()
        .map(|status| entry(status, status.is_direct_reply_to(id)))
        .collect();
    let direct = all.iter().filter(|candidate| candidate.direct).count();
    let other = all.len() - direct;

    let mut shown: Vec<Entry> = if options.all {
        all
    } else {
        all.into_iter()
            .filter(|candidate| candidate.direct)
            .collect()
    };
    for (index, candidate) in shown.iter_mut().enumerate() {
        candidate.n = index + 1;
    }

    let mut report = Report::new();

    if options.json {
        let payload = RepliesJson {
            post: Some(PostJson {
                id: post.id.clone(),
                url: post.url.clone(),
                author: post.author.screen_name.clone(),
                text: post.text.clone(),
                time: post.time(),
                replies: post.replies,
            }),
            pages: conversation.pages,
            collected: direct + other,
            direct,
            other,
            stopped: conversation.stop.label(),
            entries: shown,
        };
        let text = serde_json::to_string_pretty(&payload)
            .map_err(|error| Fail::environment(format!("could not render JSON: {error}")))?;
        report.content(text);
        return Ok(contract::Outcome::from_report(report));
    }

    report.header(
        crate::TOOL,
        "replies",
        "api.fxtwitter.com",
        &format!("post {id}"),
    );
    report.note(format!(
        "# {direct} direct, {other} other · {} collected over {} page(s)",
        direct + other,
        conversation.pages
    ));
    if let (Some(first), Some(last)) = (shown.first(), shown.last()) {
        report.note(format!("# {} .. {}", first.time, last.time));
    }
    report.note("# columns: n · time · author · status · direct · replies · text");

    for candidate in &shown {
        report.content(format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}",
            candidate.n,
            candidate.time,
            candidate.author,
            candidate.status_id,
            if candidate.direct { "yes" } else { "no" },
            candidate.replies,
            candidate.text
        ));
    }

    if other > 0 && !options.all {
        report.bound(format!(
            "{other} statuses that are not direct replies are omitted · --all includes them"
        ));
    }
    match conversation.stop {
        fxtwitter::Stop::End => {}
        fxtwitter::Stop::PageLimit => report.bound(format!(
            "paging stopped at {} pages; the conversation continues",
            fxtwitter::MAX_PAGES
        )),
        fxtwitter::Stop::StatusLimit => report.bound(format!(
            "paging stopped at {} statuses; the conversation continues",
            fxtwitter::MAX_STATUSES
        )),
        fxtwitter::Stop::EmptyPages => {
            report.bound("paging stopped after 5 empty pages; the conversation may continue")
        }
    }
    let collected_direct = i64::try_from(direct).unwrap_or(i64::MAX);
    if post.replies > collected_direct {
        report.bound(format!(
            "the post reports {} replies; {direct} direct replies were collected",
            post.replies
        ));
    }

    Ok(contract::Outcome::from_report(report))
}

pub fn draw(id: &str, options: &DrawOptions) -> Result<Outcome, Fail> {
    let conversation = fxtwitter::fetch(id)?;
    let post = conversation
        .root
        .as_ref()
        .ok_or_else(|| Fail::environment("FxTwitter returned no post for that id"))?;

    let pool = eligible(&conversation, id, options);
    let pool_len = pool.len();
    let winners = options.winners;
    if pool_len < winners {
        return Err(Fail::usage(format!(
            "--winners {winners} is more than the {pool_len} eligible entries · widen the pool with --all, or pick fewer"
        )));
    }

    let pool_digest = digest_pool(&pool);
    let seed = options.seed.clone().unwrap_or_else(generated_seed);
    let picked = pick(pool, winners, &seed);

    let mut report = Report::new();
    report.header(
        crate::TOOL,
        "draw",
        "api.fxtwitter.com",
        &format!("post {id}"),
    );
    report.note(format!(
        "# {winners} winners from {pool_len} eligible · seed {} · reuse with --seed {}",
        contract::shell_word(&seed),
        contract::shell_word(&seed)
    ));
    report.note(format!(
        "# pool: sha256 {pool_digest} over {pool_len} status ids, sorted"
    ));
    report.note("# order: sha256(seed · newline · status id), ascending");
    if !options.exclude.is_empty() {
        report.bound(format!(
            "excluded by handle: {}",
            options.exclude.join(", ")
        ));
    }
    if !options.one_per_author {
        report.bound(
            "one entry per status, not per author · --one-per-author keeps an author's earliest",
        );
    }
    report.bound(format!(
        "post author @{} removed · eligibility (follow, unmentioned answer) is not judged",
        post.author.screen_name
    ));

    for (index, candidate) in picked.iter().enumerate() {
        report.content(format!(
            "{}\t{}\t{}\t{}\t{}",
            index + 1,
            candidate.author,
            candidate.status_id,
            candidate.time,
            candidate.text
        ));
    }

    Ok(contract::Outcome::from_report(report))
}

/// The pool: the statuses a draw may choose from, numbered in table order.
fn eligible(conversation: &Conversation, post_id: &str, options: &DrawOptions) -> Vec<Entry> {
    let post_author = conversation
        .root
        .as_ref()
        .map(|post| post.author.screen_name.as_str())
        .unwrap_or_default();

    let excluded: HashSet<String> = options
        .exclude
        .iter()
        .flat_map(|raw| raw.split(','))
        .map(|handle| handle.trim().trim_start_matches('@').to_ascii_lowercase())
        .filter(|handle| !handle.is_empty())
        .collect();

    let mut pool: Vec<Entry> = conversation
        .statuses
        .iter()
        .filter(|status| options.all || status.is_direct_reply_to(post_id))
        .filter(|status| !status.author.screen_name.eq_ignore_ascii_case(post_author))
        .filter(|status| !excluded.contains(&status.author.screen_name.to_ascii_lowercase()))
        .map(|status| entry(status, status.is_direct_reply_to(post_id)))
        .collect();

    if options.one_per_author {
        pool.sort_by(|a, b| {
            a.created_timestamp
                .cmp(&b.created_timestamp)
                .then_with(|| a.status_id.cmp(&b.status_id))
        });
        let mut seen = HashSet::new();
        pool.retain(|candidate| seen.insert(candidate.author.to_ascii_lowercase()));
    }

    for (index, candidate) in pool.iter_mut().enumerate() {
        candidate.n = index + 1;
    }
    pool
}

fn pick(pool: Vec<Entry>, winners: usize, seed: &str) -> Vec<Entry> {
    let mut keyed: Vec<([u8; 32], Entry)> = pool
        .into_iter()
        .map(|candidate| (digest(seed, &candidate.status_id), candidate))
        .collect();
    keyed.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.status_id.cmp(&b.1.status_id))
    });
    keyed
        .into_iter()
        .take(winners)
        .map(|(_, candidate)| candidate)
        .collect()
}

fn entry(status: &Status, direct: bool) -> Entry {
    Entry {
        n: 0,
        status_id: status.id.clone(),
        author: status.author.screen_name.clone(),
        name: status.author.name.clone(),
        time: status.time(),
        created_timestamp: status.created_timestamp,
        direct,
        replies: status.replies,
        text: status.flat_text(),
    }
}

fn digest(seed: &str, status_id: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(seed.as_bytes());
    hasher.update(b"\n");
    hasher.update(status_id.as_bytes());
    hasher.finalize().into()
}

fn digest_pool(pool: &[Entry]) -> String {
    let mut ids: Vec<&str> = pool
        .iter()
        .map(|candidate| candidate.status_id.as_str())
        .collect();
    ids.sort_unstable();
    let mut hasher = Sha256::new();
    for id in ids {
        hasher.update(id.as_bytes());
        hasher.update(b"\n");
    }
    hex(&hasher.finalize())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// A seed that is unlikely to repeat without one being given: wall-clock nanoseconds and the pid.
fn generated_seed() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    format!("{nanos:x}-{:x}", std::process::id())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fxtwitter::{Author, ReplyingTo};

    fn status(id: &str, author: &str, timestamp: i64, reply_to: Option<&str>) -> Status {
        Status {
            id: id.to_string(),
            url: format!("https://x.com/{author}/status/{id}"),
            text: format!("entry {id}"),
            author: Author {
                screen_name: author.to_string(),
                name: author.to_uppercase(),
            },
            created_at: String::new(),
            created_timestamp: timestamp,
            replies: 0,
            replying_to: reply_to.map(|parent| ReplyingTo {
                status: Some(parent.to_string()),
                screen_name: None,
            }),
        }
    }

    fn conversation(statuses: Vec<Status>) -> Conversation {
        Conversation {
            root: Some(status("100", "organiser", 100, None)),
            statuses,
            pages: 1,
            stop: crate::fxtwitter::Stop::End,
        }
    }

    fn options() -> DrawOptions {
        DrawOptions {
            all: false,
            winners: 2,
            seed: Some("pirate".to_string()),
            exclude: Vec::new(),
            one_per_author: false,
        }
    }

    #[test]
    fn direct_replies_are_the_pool_by_default() {
        let conversation = conversation(vec![
            status("1", "a", 1, Some("100")),
            status("2", "b", 2, Some("1")),
            status("3", "c", 3, None),
            status("4", "organiser", 4, Some("100")),
        ]);
        let pool = eligible(&conversation, "100", &options());
        assert_eq!(pool.len(), 1);
        assert_eq!(pool[0].author, "a");
    }

    #[test]
    fn all_widens_the_pool_and_exclusions_narrow_it() {
        let mut options = options();
        options.all = true;
        options.exclude = vec!["@B, a".to_string()];
        let conversation = conversation(vec![
            status("1", "a", 1, Some("100")),
            status("2", "b", 2, Some("1")),
            status("3", "c", 3, None),
            status("4", "organiser", 4, Some("100")),
        ]);
        let pool = eligible(&conversation, "100", &options);
        assert_eq!(pool.len(), 1);
        assert_eq!(pool[0].author, "c");
    }

    #[test]
    fn one_per_author_keeps_the_earliest() {
        let mut options = options();
        options.one_per_author = true;
        let conversation = conversation(vec![
            status("9", "a", 9, Some("100")),
            status("1", "a", 1, Some("100")),
        ]);
        let pool = eligible(&conversation, "100", &options);
        assert_eq!(pool.len(), 1);
        assert_eq!(pool[0].status_id, "1");
    }

    #[test]
    fn the_same_seed_picks_the_same_winners() {
        let conversation = conversation(vec![
            status("1", "a", 1, Some("100")),
            status("2", "b", 2, Some("100")),
            status("3", "c", 3, Some("100")),
            status("4", "d", 4, Some("100")),
        ]);
        let first = pick(eligible(&conversation, "100", &options()), 2, "pirate");
        let second = pick(eligible(&conversation, "100", &options()), 2, "pirate");
        assert_eq!(
            first
                .iter()
                .map(|entry| &entry.status_id)
                .collect::<Vec<_>>(),
            second
                .iter()
                .map(|entry| &entry.status_id)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_pool_digest_ignores_order_and_changes_with_membership() {
        let conversation = conversation(vec![
            status("1", "a", 1, Some("100")),
            status("2", "b", 2, Some("100")),
        ]);
        let one = digest_pool(&eligible(&conversation, "100", &options()));
        let two = digest_pool(&eligible(&conversation, "100", &options()));
        assert_eq!(one, two);

        let mut options = options();
        options.exclude = vec!["a".to_string()];
        let smaller = digest_pool(&eligible(&conversation, "100", &options));
        assert_ne!(one, smaller);
    }
}
