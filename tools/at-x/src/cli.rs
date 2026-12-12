//! Argument parsing — a closed grammar of a verb and a post.
//!
//! Each verb accepts its own flags and refuses the other's, so an approval over this grammar is a
//! complete description of what the tool can be asked to do. There is no `--host`, no pass-through,
//! and no base URL: the post argument names an id, and the host is a constant.

use crate::contract::{Exit, Fail};
use crate::verbs::{self, DrawOptions, RepliesOptions};

pub fn run(args: &[String]) -> i32 {
    match dispatch(args) {
        Ok(exit) => exit.code(),
        Err(fail) => {
            eprintln!("{}: {}", crate::TOOL, fail.message);
            fail.exit.code()
        }
    }
}

fn dispatch(args: &[String]) -> Result<Exit, Fail> {
    let Some(first) = args.first() else {
        print!("{}", help());
        return Ok(Exit::Results);
    };

    match first.as_str() {
        "-h" | "--help" | "help" => {
            print!("{}", help());
            return Ok(Exit::Results);
        }
        "--version" => {
            println!("{} {}", crate::TOOL, crate::VERSION);
            return Ok(Exit::Results);
        }
        _ => {}
    }

    match first.as_str() {
        "replies" => replies(&args[1..]),
        "draw" => draw(&args[1..]),
        other => Err(Fail::usage(format!(
            "unknown verb `{other}` · verbs: replies, draw"
        ))),
    }
}

fn replies(args: &[String]) -> Result<Exit, Fail> {
    let mut options = RepliesOptions {
        all: false,
        json: false,
    };
    let mut positionals = Vec::new();
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "--all" => options.all = true,
            "--json" => options.json = true,
            "-h" | "--help" => {
                print!("{}", help());
                return Ok(Exit::Results);
            }
            other if other.starts_with('-') => return Err(unknown_flag(other, "replies")),
            other => positionals.push(other.to_string()),
        }
        index += 1;
    }

    let post = one_post(&positionals)?;
    finish(verbs::replies(&post, &options)?)
}

fn draw(args: &[String]) -> Result<Exit, Fail> {
    let mut all = false;
    let mut one_per_author = false;
    let mut winners = None;
    let mut seed = None;
    let mut exclude = Vec::new();
    let mut positionals = Vec::new();
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "--all" => all = true,
            "--one-per-author" => one_per_author = true,
            "--winners" => {
                let value = take_value(args, &mut index, "--winners")?;
                winners = Some(parse_count(&value)?);
            }
            "--seed" => seed = Some(take_value(args, &mut index, "--seed")?),
            "--exclude" => exclude.push(take_value(args, &mut index, "--exclude")?),
            "-h" | "--help" => {
                print!("{}", help());
                return Ok(Exit::Results);
            }
            other if other.starts_with('-') => return Err(unknown_flag(other, "draw")),
            other => positionals.push(other.to_string()),
        }
        index += 1;
    }

    let post = one_post(&positionals)?;
    let winners = winners.ok_or_else(|| Fail::usage("`draw` needs --winners <n>"))?;
    finish(verbs::draw(
        &post,
        &DrawOptions {
            all,
            winners,
            seed,
            exclude,
            one_per_author,
        },
    )?)
}

fn take_value(args: &[String], index: &mut usize, flag: &str) -> Result<String, Fail> {
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| Fail::usage(format!("`{flag}` needs a value")))
}

fn parse_count(raw: &str) -> Result<usize, Fail> {
    let parsed: usize = raw
        .parse()
        .map_err(|_| Fail::usage(format!("`{raw}` is not a count")))?;
    if parsed == 0 {
        return Err(Fail::usage("--winners must be at least 1"));
    }
    Ok(parsed)
}

fn one_post(positionals: &[String]) -> Result<String, Fail> {
    match positionals {
        [post] => crate::fxtwitter::post_id(post),
        [] => Err(Fail::usage(
            "name a post: a status URL, or the numeric id at the end of one",
        )),
        [_, extra, ..] => Err(Fail::usage(format!(
            "one post at a time · unexpected `{extra}`"
        ))),
    }
}

fn unknown_flag(flag: &str, verb: &str) -> Fail {
    Fail::usage(format!(
        "`{verb}` has no `{flag}` · run `{} help`",
        crate::TOOL
    ))
}

fn finish(outcome: crate::contract::Outcome) -> Result<Exit, Fail> {
    let rendered = outcome.report.render();
    if !rendered.is_empty() {
        print!("{rendered}");
    }
    Ok(outcome.exit)
}

fn help() -> String {
    format!(
        "{tool} — read an X post's replies, and draw from them

  {tool} replies <post>              the replies, chronological, one row each
  {tool} draw <post> --winners <n>   a selection keyed by a seed that is printed

post is a status URL or the numeric id at the end of one:

  https://x.com/DamonOehlman/status/2125768939397619878
  2125768939397619878

replies flags
  --all               include statuses that are not direct replies
  --json              typed JSON instead of the table

draw flags
  --winners <n>       how many to pick (required)
  --seed <s>          reuse a draw; the seed is printed either way
  --exclude <handle>  drop an author; repeatable or comma-separated
  --one-per-author    keep each author's earliest entry
  --all               draw from every status in the thread, not only direct replies

The source is FxTwitter's conversation view: GET to api.fxtwitter.com, no credential, no
redirect, no other host. Eligibility is not judged — the table is the evidence, and the seed
and pool digest are the audit trail.
",
        tool = crate::TOOL
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_count_must_parse_and_be_positive() {
        assert_eq!(parse_count("10").unwrap(), 10);
        assert!(parse_count("0").is_err());
        assert!(parse_count("ten").is_err());
    }

    #[test]
    fn one_post_accepts_a_url_and_refuses_two() {
        assert_eq!(
            one_post(&["https://x.com/a/status/123".to_string()]).unwrap(),
            "123"
        );
        assert!(one_post(&[]).is_err());
        assert!(one_post(&["1".to_string(), "2".to_string()]).is_err());
    }
}
