// Copyright (c) Michael Grier.

use std::cell::RefCell;
use std::ffi::OsString;
use std::path::PathBuf;

use crate::install::{InstallJarError, InstalledJar};
use crate::outcome;

use super::{CliOutcome, DispatchRequest, dispatch_with};

fn args(values: &[&str]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

fn request<'a>(args: &'a [OsString], cache: &'a PathBuf) -> DispatchRequest<'a> {
    DispatchRequest {
        pin_text: crate::tlc::PIN_TEXT,
        java_home: None,
        cache_root: cache,
        args,
        env: &[],
        github_token: Some("not-on-command-line"),
    }
}

#[test]
fn a_missing_verb_is_top_level_usage() {
    let args = Vec::new();
    let cache = PathBuf::from(".");
    let called = RefCell::new(false);
    let outcome = dispatch_with(&request(&args, &cache), &|_, _, _| {
        *called.borrow_mut() = true;
        Err(InstallJarError::InvalidPin)
    });
    assert_eq!(outcome.exit_code, outcome::exits::USAGE);
    assert!(outcome.stderr.contains("usage"));
    assert!(!*called.borrow());
}

#[test]
fn an_unknown_verb_is_usage() {
    let args = args(&["other"]);
    let cache = PathBuf::from(".");
    let called = RefCell::new(false);
    let outcome = dispatch_with(&request(&args, &cache), &|_, _, _| {
        *called.borrow_mut() = true;
        Err(InstallJarError::InvalidPin)
    });
    assert_eq!(outcome.exit_code, outcome::exits::USAGE);
    assert!(outcome.stderr.contains("other"));
    assert!(!*called.borrow());
}

#[test]
fn toolchain_requires_exactly_install() {
    let cache = PathBuf::from(".");
    for values in [
        &[][..],
        &["toolchain"][..],
        &["toolchain", "other"][..],
        &["toolchain", "install", "extra"][..],
    ] {
        let args = args(values);
        let outcome = dispatch_with(&request(&args, &cache), &|_, _, _| {
            panic!("bad arguments must not install")
        });
        assert_eq!(outcome.exit_code, outcome::exits::USAGE);
    }
}

#[test]
fn install_prints_downloaded_release_and_digest() {
    let args = args(&["toolchain", "install"]);
    let cache = PathBuf::from(".");
    let outcome = dispatch_with(&request(&args, &cache), &|pin, root, token| {
        assert_eq!(root, PathBuf::from(".").as_path());
        assert_eq!(pin.tlc_version, "1.8.0");
        assert_eq!(token, Some("not-on-command-line"));
        Ok(InstalledJar {
            path: root.join("jar"),
            digest: "a".repeat(64),
            downloaded: true,
        })
    });
    assert_eq!(outcome.exit_code, 0);
    assert!(outcome.stdout.contains("TLC 1.8.0"));
    assert!(outcome.stdout.contains("tla2tools.jar"));
    assert!(outcome.stdout.contains(&"a".repeat(64)));
    assert!(outcome.stdout.contains("downloaded"));
    assert!(outcome.stderr.is_empty());
}

#[test]
fn install_reports_an_existing_jar() {
    let args = args(&["toolchain", "install"]);
    let cache = PathBuf::from(".");
    let outcome = dispatch_with(&request(&args, &cache), &|_, root, _| {
        Ok(InstalledJar {
            path: root.join("jar"),
            digest: "b".repeat(64),
            downloaded: false,
        })
    });
    assert_eq!(outcome.exit_code, 0);
    assert!(outcome.stdout.contains("already present"));
}

#[test]
fn an_install_failure_is_exit_one() {
    let args = args(&["toolchain", "install"]);
    let cache = PathBuf::from(".");
    let outcome = dispatch_with(&request(&args, &cache), &|_, _, _| {
        Err(InstallJarError::Download(
            crate::download::DownloadError::Failed,
        ))
    });
    assert_eq!(outcome.exit_code, 1);
    assert_eq!(outcome.stdout, "could-not-install");
    assert!(outcome.stderr.contains("curl download failed"));
}

#[test]
fn a_bad_install_pin_or_cache_is_usage() {
    let args = args(&["toolchain", "install"]);
    let cache = PathBuf::from(".");
    let invalid_pin = dispatch_with(&request(&args, &cache), &|_, _, _| {
        Err(InstallJarError::InvalidPin)
    });
    assert_eq!(invalid_pin.exit_code, outcome::exits::USAGE);
    assert_eq!(invalid_pin.stdout, outcome::Outcome::Usage.to_string());
    let invalid_cache = dispatch_with(&request(&args, &cache), &|_, _, _| {
        Err(InstallJarError::InvalidCacheRoot)
    });
    assert_eq!(invalid_cache.exit_code, outcome::exits::USAGE);
    assert_eq!(invalid_cache.stdout, outcome::Outcome::Usage.to_string());
}

#[test]
fn a_malformed_embedded_pin_is_usage_without_installing() {
    let args = args(&["toolchain", "install"]);
    let cache = PathBuf::from(".");
    let mut bad = request(&args, &cache);
    bad.pin_text = "{}";
    let called = RefCell::new(false);
    let outcome = dispatch_with(&bad, &|_, _, _| {
        *called.borrow_mut() = true;
        Err(InstallJarError::InvalidPin)
    });
    assert_eq!(outcome, CliOutcome::usage("toolchain pin is missing"));
    assert!(!*called.borrow());
}

#[test]
fn tlc_keeps_its_outcome_and_message() {
    let args = args(&["tlc", "run"]);
    let cache = PathBuf::from(".");
    let outcome = dispatch_with(&request(&args, &cache), &|_, _, _| {
        panic!("tlc must not install")
    });
    assert_eq!(outcome.exit_code, outcome::exits::USAGE);
    assert_eq!(outcome.stdout, outcome::Outcome::Usage.to_string());
    assert!(outcome.stderr.contains("missing --spec"));
}
