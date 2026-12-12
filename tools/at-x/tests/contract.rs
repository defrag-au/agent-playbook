//! The `at-` contract, as checks rather than claims.
//!
//! `at-x` is in the read-only namespace, so the same guarantees the other members assert hold
//! here: no write call, no subprocess, and the one network adaptor named in one module. The
//! checks are structural because absence is the guarantee — a behavioural test can be passed by
//! an unlucky path, a missing `fs::write` cannot.

use std::path::Path;
use std::process::Output;

fn at_x(args: &[&str]) -> Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_at-x"))
        .args(args)
        .output()
        .expect("run at-x")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn help_names_both_verbs() {
    let out = at_x(&["--help"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let help = stdout(&out);
    assert!(help.contains("at-x replies <post>"), "{help}");
    assert!(help.contains("at-x draw <post>"), "{help}");
    assert!(help.contains("api.fxtwitter.com"), "{help}");
}

#[test]
fn version_is_a_version() {
    let out = at_x(&["--version"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).starts_with("at-x "), "{}", stdout(&out));
}

#[test]
fn an_unknown_verb_is_a_usage_error() {
    let out = at_x(&["threads", "1"]);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(stderr(&out).contains("unknown verb"), "{}", stderr(&out));
}

#[test]
fn a_flag_the_verb_does_not_take_is_refused() {
    let out = at_x(&["replies", "--winners", "3", "1"]);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("`replies` has no `--winners`"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn a_non_x_url_is_refused_before_a_socket_opens() {
    let out = at_x(&[
        "replies",
        "https://example.com/a/status/2125768939397619878",
    ]);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("is not an X post"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn no_write_api_in_the_source() {
    const FORBIDDEN: &[&str] = &[
        "fs::write",
        "File::create",
        "OpenOptions",
        "create_dir",
        "remove_file",
        "remove_dir",
        "fs::rename",
        "std::process::Command",
        "Command::new",
        "TcpStream",
        "UdpSocket",
        "std::net",
    ];

    for (name, text) in source_files() {
        for needle in FORBIDDEN {
            assert!(
                !text.contains(needle),
                "{name} contains `{needle}`; a read-only binary may not have a write path"
            );
        }
    }
}

#[test]
fn ureq_is_confined_to_the_adapter() {
    for (name, text) in source_files() {
        if name != "fxtwitter.rs" {
            assert!(
                !text.contains("ureq::"),
                "{name} reaches the network directly; only fxtwitter.rs may"
            );
        }
    }
}

/// Every source file, submodules included — the module split is a structure choice, not a
/// narrower guarantee.
fn source_files() -> Vec<(String, String)> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect(&src, &mut files);
    files
}

fn collect(directory: &Path, files: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(directory).expect("read source directory") {
        let entry = entry.expect("directory entry");
        let path = entry.path();
        if path.is_dir() {
            collect(&path, files);
            continue;
        }
        if path.extension().and_then(|extension| extension.to_str()) != Some("rs") {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .expect("file name")
            .to_string();
        let text = std::fs::read_to_string(&path).expect("read source");
        files.push((name, text));
    }
}
