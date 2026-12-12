//! The FxTwitter adaptor: one fixed host, `GET` only, no credential, no redirects.
//!
//! FxTwitter publishes a conversation view of a post at
//! `https://api.fxtwitter.com/2/conversation/<id>`: the post, a page of statuses, and a
//! `cursor.bottom` for the next page. No browser and no account are involved, which is what makes
//! a reply list — and a draw over it — reproducible on this machine rather than in whatever the
//! web client chose to render.
//!
//! The host and the path are constants. The caller supplies a status id and nothing else, so an
//! approval over this binary covers a network read of one API, not an HTTP client.

use std::collections::HashSet;
use std::time::Duration;

use serde::Deserialize;

use crate::contract::Fail;

/// The one host this binary may reach, and the only path it may ask for.
pub const BASE: &str = "https://api.fxtwitter.com/2/conversation";

/// A conversation page is a few hundred kilobytes; this is far beyond any legitimate answer.
pub const MAX_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;

/// Hard stops, so a conversation that keeps handing back a cursor cannot run forever.
pub const MAX_PAGES: usize = 60;
pub const MAX_STATUSES: usize = 2000;

/// One page of the conversation, as published.
#[derive(Debug, Clone, Deserialize)]
pub struct Page {
    pub code: i64,
    #[serde(default)]
    pub message: Option<String>,
    /// Present on the first page: the post the conversation belongs to.
    #[serde(default)]
    pub status: Option<Status>,
    #[serde(default)]
    pub replies: Vec<Status>,
    #[serde(default)]
    pub cursor: Option<Cursor>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Cursor {
    #[serde(default)]
    pub bottom: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Status {
    pub id: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub text: String,
    pub author: Author,
    /// `Thu Nov 26 01:49:44 +0000 2026`, kept verbatim beside the epoch seconds.
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub created_timestamp: i64,
    /// How many replies this status itself received.
    #[serde(default)]
    pub replies: i64,
    #[serde(default)]
    pub replying_to: Option<ReplyingTo>,
}

impl Status {
    /// Whether this status answers the post, rather than another reply or the post's own thread.
    pub fn is_direct_reply_to(&self, post_id: &str) -> bool {
        self.replying_to
            .as_ref()
            .and_then(|to| to.status.as_deref())
            == Some(post_id)
    }

    /// UTC, ISO-8601, seconds resolution.
    pub fn time(&self) -> String {
        iso8601(self.created_timestamp)
    }

    /// The text on one line, so a tab-separated table stays a table.
    pub fn flat_text(&self) -> String {
        flatten(&self.text)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Author {
    pub screen_name: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReplyingTo {
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub screen_name: Option<String>,
}

/// Why the paging stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// The conversation ended: no cursor, or a page that only repeated statuses already seen.
    End,
    /// [`MAX_PAGES`] was reached.
    PageLimit,
    /// [`MAX_STATUSES`] was reached.
    StatusLimit,
    /// Five empty pages in a row; a later cursor may still lead somewhere.
    EmptyPages,
}

impl Stop {
    /// Whether statuses may still be missing.
    pub fn incomplete(self) -> bool {
        !matches!(self, Self::End)
    }

    /// The word a JSON reader sees.
    pub fn label(self) -> &'static str {
        match self {
            Self::End => "end",
            Self::PageLimit => "page-limit",
            Self::StatusLimit => "status-limit",
            Self::EmptyPages => "empty-pages",
        }
    }
}

/// Every unique status collected from the conversation, oldest first.
#[derive(Debug, Clone)]
pub struct Conversation {
    pub root: Option<Status>,
    pub statuses: Vec<Status>,
    pub pages: usize,
    pub stop: Stop,
}

/// Fetch the conversation around one status.
pub fn fetch(id: &str) -> Result<Conversation, Fail> {
    let agent = agent();
    let mut url = format!("{BASE}/{id}");
    let mut seen = HashSet::new();
    let mut statuses: Vec<Status> = Vec::new();
    let mut root: Option<Status> = None;
    let mut pages = 0;
    let mut stop = Stop::PageLimit;
    let mut previous_cursor: Option<String> = None;
    let mut empty_streak = 0;

    while pages < MAX_PAGES {
        pages += 1;
        let body = get(&agent, &url, pages)?;
        let page: Page = serde_json::from_slice(&body).map_err(|error| {
            Fail::environment(format!(
                "FxTwitter page {pages} was not the conversation JSON: {error}"
            ))
        })?;

        if page.code != 200 {
            let message = page.message.unwrap_or_else(|| "no message".to_string());
            return Err(Fail::environment(format!(
                "FxTwitter answered {}: {message}",
                page.code
            )));
        }

        if root.is_none() {
            root = page.status;
        }

        // A page with the same ids as an earlier one is the paging looping, whatever its cursor
        // says. An empty page is not that: the conversation tree is not dealt out contiguously,
        // and one empty page is routinely followed by new statuses.
        let returned = page.replies.len();
        let mut added = 0;
        for status in page.replies {
            if seen.insert(status.id.clone()) {
                statuses.push(status);
                added += 1;
            }
        }

        if statuses.len() >= MAX_STATUSES {
            statuses.truncate(MAX_STATUSES);
            stop = Stop::StatusLimit;
            break;
        }

        if returned == 0 {
            empty_streak += 1;
            if empty_streak >= 5 {
                stop = Stop::EmptyPages;
                break;
            }
        } else if added == 0 {
            // A page that returns only statuses already seen is the paging looping back.
            stop = Stop::End;
            break;
        } else {
            empty_streak = 0;
        }

        let Some(bottom) = page.cursor.and_then(|cursor| cursor.bottom) else {
            stop = Stop::End;
            break;
        };

        // A page can be empty and still carry a live cursor. Only a cursor that repeats means
        // the paging has looped.
        if previous_cursor.as_deref() == Some(bottom.as_str()) {
            stop = Stop::End;
            break;
        }
        previous_cursor = Some(bottom.clone());
        url = format!("{BASE}/{id}?cursor={}", encode_component(&bottom));
    }

    statuses.sort_by(|a, b| {
        a.created_timestamp
            .cmp(&b.created_timestamp)
            .then_with(|| a.id.cmp(&b.id))
    });

    Ok(Conversation {
        root,
        statuses,
        pages,
        stop,
    })
}

fn agent() -> ureq::Agent {
    ureq::Agent::new_with_config(
        ureq::config::Config::builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(45)))
            .user_agent(format!("{}/{}", crate::TOOL, crate::VERSION))
            .build(),
    )
}

fn get(agent: &ureq::Agent, url: &str, page: usize) -> Result<Vec<u8>, Fail> {
    let mut response = agent
        .get(url)
        .header("accept", "application/json")
        .call()
        .map_err(|error| {
            Fail::environment(format!(
                "GET conversation page {page} did not complete: {error}"
            ))
        })?;

    let status = response.status().as_u16();
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_RESPONSE_BYTES)
        .read_to_vec()
        .map_err(|error| {
            Fail::environment(format!(
                "conversation page {page} answered {status} but the body could not be read: {error}"
            ))
        })?;

    if (200..300).contains(&status) {
        return Ok(bytes);
    }

    let excerpt: String = String::from_utf8_lossy(&bytes).chars().take(200).collect();
    let excerpt = if excerpt.is_empty() {
        "(empty body)".to_string()
    } else {
        excerpt
    };
    Err(Fail::environment(format!(
        "FxTwitter answered HTTP {status} on page {page}: {excerpt}"
    )))
}

/// A status URL or a bare id, and nothing else.
///
/// `//` in a URL is not a hierarchy this tool follows: the host is checked against the two X
/// domains, `/status/<digits>` is the only shape accepted, and a query string or fragment is
/// dropped rather than pasted into the API path.
pub fn post_id(raw: &str) -> Result<String, Fail> {
    let trimmed = raw.trim();
    if is_status_id(trimmed) {
        return Ok(trimmed.to_string());
    }

    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    let Some((host, rest)) = without_scheme.split_once('/') else {
        return Err(unknown_post(raw));
    };

    const HOSTS: &[&str] = &[
        "x.com",
        "www.x.com",
        "mobile.x.com",
        "twitter.com",
        "www.twitter.com",
        "mobile.twitter.com",
    ];
    if !HOSTS.contains(&host.to_ascii_lowercase().as_str()) {
        return Err(unknown_post(raw));
    }

    let path = rest.split(['?', '#']).next().unwrap_or(rest);
    let Some((_, tail)) = path.split_once("/status/") else {
        return Err(unknown_post(raw));
    };
    let candidate = tail.split('/').next().unwrap_or(tail);
    if is_status_id(candidate) {
        Ok(candidate.to_string())
    } else {
        Err(unknown_post(raw))
    }
}

fn is_status_id(raw: &str) -> bool {
    !raw.is_empty() && raw.bytes().all(|byte| byte.is_ascii_digit())
}

fn unknown_post(raw: &str) -> Fail {
    Fail::usage(format!(
        "`{raw}` is not an X post · give a status URL or a numeric id"
    ))
}

/// Percent-encode one query value, keeping the unpadded base64url alphabet a cursor uses.
pub fn encode_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Collapse every run of whitespace, so one status is one line in a table.
pub fn flatten(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Epoch seconds as UTC, ISO-8601. A timestamp that is not a positive `u64` is printed as given.
fn iso8601(timestamp: i64) -> String {
    let Ok(seconds) = u64::try_from(timestamp) else {
        return timestamp.to_string();
    };
    match std::time::UNIX_EPOCH.checked_add(Duration::from_secs(seconds)) {
        Some(time) => crate::contract::iso8601_utc(time),
        None => timestamp.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_url_yields_its_id() {
        assert_eq!(
            post_id("https://x.com/DamonOehlman/status/2125768939397619878").unwrap(),
            "2125768939397619878"
        );
        assert_eq!(
            post_id("https://twitter.com/DamonOehlman/status/2125768939397619878").unwrap(),
            "2125768939397619878"
        );
    }

    #[test]
    fn a_bare_id_is_accepted() {
        assert_eq!(
            post_id(" 2125768939397619878 ").unwrap(),
            "2125768939397619878"
        );
    }

    #[test]
    fn a_query_string_does_not_change_the_id() {
        assert_eq!(
            post_id("https://x.com/DamonOehlman/status/2125768939397619878?s=46&t=abc").unwrap(),
            "2125768939397619878"
        );
    }

    #[test]
    fn another_host_is_refused() {
        let fail = post_id("https://example.com/DamonOehlman/status/2125768939397619878");
        assert_eq!(fail.unwrap_err().exit, crate::contract::Exit::Usage);
    }

    #[test]
    fn a_profile_url_is_refused() {
        assert!(post_id("https://x.com/DamonOehlman").is_err());
        assert!(post_id("https://x.com/DamonOehlman/status/not-a-number").is_err());
    }

    #[test]
    fn encoding_keeps_base64url_and_escapes_the_rest() {
        assert_eq!(encode_component("DAA-_abc.Z"), "DAA-_abc.Z");
        assert_eq!(encode_component("a+b/c="), "a%2Bb%2Fc%3D");
    }

    #[test]
    fn flatten_collapses_newlines_and_tabs() {
        assert_eq!(flatten("one\n\ntwo\tthree "), "one two three");
    }

    #[test]
    fn only_a_reply_to_the_post_is_direct() {
        let direct = Status {
            id: "2".into(),
            url: String::new(),
            text: String::new(),
            author: Author {
                screen_name: "a".into(),
                name: "A".into(),
            },
            created_at: String::new(),
            created_timestamp: 1,
            replies: 0,
            replying_to: Some(ReplyingTo {
                status: Some("1".into()),
                screen_name: Some("poster".into()),
            }),
        };
        assert!(direct.is_direct_reply_to("1"));

        let nested = Status {
            replying_to: Some(ReplyingTo {
                status: Some("3".into()),
                screen_name: Some("a".into()),
            }),
            ..direct.clone()
        };
        assert!(!nested.is_direct_reply_to("1"));

        let continuation = Status {
            replying_to: None,
            ..direct
        };
        assert!(!continuation.is_direct_reply_to("1"));
    }
}
