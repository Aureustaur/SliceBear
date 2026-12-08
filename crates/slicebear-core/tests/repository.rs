//! Repository hygiene: the vendor reference bundle carries live Moonraker and OctoPrint API
//! keys, so neither it nor its key material may ever be committed or pushed.
//!
//! Skipped when git is unavailable or the crate is not inside a checkout (a source tarball,
//! a vendored copy), so it never fails for the wrong reason.

use std::process::{Command, Output};

fn git(root: &str, args: &[&str]) -> Output {
    Command::new("git")
        .args(["-C", root])
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("could not run `git {}`: {error}", args.join(" ")))
}

fn stdout(output: &Output) -> String {
    assert!(output.status.success(), "git exited with {}", output.status);
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Whether `.gitignore` covers `path`, independent of what is on disk or in the index.
fn ignores(root: &str, path: &str) -> bool {
    git(root, &["check-ignore", "--no-index", "-q", path])
        .status
        .success()
}

/// The one rule both the `.gitignore` entry and every check here agree on: any path with a
/// `reference` segment, in any case.
fn is_reference_path(path: &str) -> bool {
    path.split('/')
        .any(|segment| segment.eq_ignore_ascii_case("reference"))
}

/// Commits in any local ref that touched a reference path. Reads
/// `git log --all --name-only --pretty=format:COMMIT <hash>` output.
fn parse_leaks(log: &str) -> Vec<String> {
    let mut commits = Vec::new();
    let mut hash = String::new();
    let mut leaks = false;
    for line in log.lines() {
        if let Some(next) = line.strip_prefix("COMMIT ") {
            if leaks && !hash.is_empty() {
                commits.push(std::mem::take(&mut hash));
            }
            hash = next.trim().to_string();
            leaks = false;
        } else if !line.is_empty() && is_reference_path(line) {
            leaks = true;
        }
    }
    if leaks && !hash.is_empty() {
        commits.push(hash);
    }
    commits
}

/// Whether a remote-tracking branch already contains one of those commits. That is the
/// difference between rotating the keys and rewriting the local history.
fn reached_a_remote(root: &str, commits: &[String]) -> bool {
    commits.iter().any(|hash| {
        !stdout(&git(root, &["branch", "-r", "--contains", hash]))
            .trim()
            .is_empty()
    })
}

#[test]
fn the_reference_bundle_never_reaches_the_remote() {
    let root = match Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .output()
    {
        Ok(top) if top.status.success() => String::from_utf8_lossy(&top.stdout).trim().to_string(),
        _ => return, // no git, or not inside a checkout
    };
    assert!(
        !root.is_empty(),
        "git rev-parse returned no repository root"
    );

    // The rule is in place. `reference/` is probed with the slash so the check holds on a
    // fresh clone, where the folder has never existed.
    for path in ["reference/", ".env", ".env.local"] {
        assert!(
            ignores(&root, path),
            "{path} must stay ignored: .gitignore needs a rule that covers it"
        );
    }

    // Nothing under it is in the index.
    let index = stdout(&git(&root, &["ls-files", "-z"]));
    let tracked: Vec<&str> = index
        .split('\0')
        .filter(|path| is_reference_path(path))
        .collect();
    assert!(
        tracked.is_empty(),
        "the reference bundle must never be committed, but these paths are tracked:\n{}",
        tracked.join("\n")
    );

    // No ref that exists here carries it, so a push cannot send it.
    let leaked = parse_leaks(&stdout(&git(
        &root,
        &["log", "--all", "--name-only", "--pretty=format:COMMIT %H"],
    )));
    assert!(
        leaked.is_empty(),
        "the reference bundle is in local history:\n{}\n{}",
        leaked.join("\n"),
        if reached_a_remote(&root, &leaked) {
            "Those commits are on a remote branch: rotate the Moonraker and OctoPrint keys now."
        } else {
            "They are local only: rewrite that history before the next push."
        }
    );
}

#[test]
fn a_leak_is_reported_as_the_commits_that_carried_it() {
    let log = concat!(
        "COMMIT aaaa\nreference/x.ini\n\n",
        "COMMIT bbbb\nsrc/main.rs\ncrates/lib.rs\n\n",
        "COMMIT cccc\ndocs/Reference/notes.md\n\n",
        "COMMIT dddd\n",
    );
    assert_eq!(parse_leaks(log), vec!["aaaa", "cccc"]);
    assert!(parse_leaks("COMMIT eeee\nsrc/lib.rs\n").is_empty());
    assert!(parse_leaks("").is_empty());
}
