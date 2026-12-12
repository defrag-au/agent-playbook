//! `at-x` — read an X post's replies, and draw from them reproducibly.
//!
//! The source is FxTwitter's conversation view: one fixed host, `GET` only, no credential, no
//! redirect, no subprocess, and no way for the caller to name another host. The post is given as
//! a status URL or a numeric id; everything else is derived.
//!
//! The grammar is a verb and a post:
//!
//! * `at-x replies <post>` — the replies, chronological, one tab-separated row each.
//! * `at-x draw <post> --winners N` — a selection keyed by `sha256(seed, status id)`, with the
//!   seed and a digest of the pool printed beside it.
//!
//! `replies` is the evidence; `draw` is the arithmetic over it. Neither judges eligibility: for a
//! competition, following the organiser and having an unmentioned answer are facts a person
//! checks against the table, not claims this tool can make.

pub mod cli;
pub mod fxtwitter;
pub mod verbs;

pub use at_core::contract;

/// The name a transcript and an allowlist entry use.
pub const TOOL: &str = "at-x";

/// The crate version, so a caller can tell two installs apart.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Run with the arguments after the binary name. Returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    cli::run(args)
}
