// Copyright (c) Michael Grier.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::{DownloadError, DownloadRequest, Downloaded, fetch, system_curl};
use crate::toolchain::sha256_hex;

const STAND_IN_BYTES: &[u8] = b"curl-standin";

struct Fixture {
    root: PathBuf,
    curl: PathBuf,
    destination: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("master-control-curl-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&root).expect("fixture");
        let curl = stand_in(&root);
        let destination = root.join("download.partial");
        Self {
            root,
            curl,
            destination,
        }
    }

    fn request(&self) -> DownloadRequest<'_> {
        DownloadRequest {
            curl: &self.curl,
            url: "https://example.test/archive",
            destination: &self.destination,
            max_bytes: 1024,
            max_time_secs: 60,
            follow_redirects: true,
            authorization: None,
        }
    }

    fn args(&self) -> Vec<String> {
        lines(&self.root.join("args.txt"))
    }

    fn stdin(&self) -> String {
        std::fs::read_to_string(self.root.join("stdin.txt")).expect("stdin")
    }

    fn marker(&self, name: &str) {
        std::fs::write(self.root.join(name), []).expect("marker");
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[cfg(windows)]
fn stand_in(root: &Path) -> PathBuf {
    let path = root.join("curl.cmd");
    std::fs::write(
        &path,
        br#"@echo off
setlocal EnableExtensions DisableDelayedExpansion
> "%~dp0args.txt" (for %%A in (%*) do @echo %%~A)
more > "%~dp0stdin.txt"
if exist "%~dp0fail" exit /b 7
set "out="
:parse
if "%~1"=="" goto run
if "%~1"=="--output" (
  set "out=%~2"
  shift
  shift
  goto parse
)
shift
goto parse
:run
<nul set /p "x=curl-standin">"%out%"
exit /b 0
"#,
    )
    .expect("stand-in");
    path
}

#[cfg(unix)]
fn stand_in(root: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let path = root.join("curl");
    std::fs::write(
        &path,
        r#"#!/bin/sh
printf '%s\n' "$@" > "$(dirname "$0")/args.txt"
cat > "$(dirname "$0")/stdin.txt"
[ -f "$(dirname "$0")/fail" ] && exit 7
out=
while [ "$#" -gt 0 ]; do
    if [ "$1" = "--output" ]; then
        out=$2
        shift 2
    else
        shift
    fi
done
printf 'curl-standin' > "$out"
"#,
    )
    .expect("stand-in");
    let mut permissions = std::fs::metadata(&path).expect("metadata").permissions();
    permissions.set_mode(0o700);
    std::fs::set_permissions(&path, permissions).expect("permissions");
    path
}

fn lines(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .expect("read lines")
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn success_returns_the_destination_and_sha256() {
    let fixture = Fixture::new();
    let downloaded = fetch(&fixture.request()).expect("download");
    assert_eq!(
        downloaded,
        Downloaded {
            path: fixture.destination.clone(),
            sha256: sha256_hex(STAND_IN_BYTES),
        }
    );
    assert_eq!(
        std::fs::read(&fixture.destination).expect("read"),
        STAND_IN_BYTES
    );
}

#[test]
fn curl_receives_the_safety_and_limit_arguments() {
    let fixture = Fixture::new();
    fetch(&fixture.request()).expect("download");
    let args = fixture.args();
    for expected in [
        "-q",
        "--fail",
        "--location",
        "--max-redirs",
        "5",
        "--proto",
        "=https",
        "--proto-redir",
        "--connect-timeout",
        "30",
        "--speed-limit",
        "1",
        "--speed-time",
        "30",
        "--max-time",
        "60",
        "--max-filesize",
        "1024",
        "--remove-on-error",
        "--output",
        "https://example.test/archive",
    ] {
        assert!(
            args.iter().any(|arg| arg == expected),
            "missing {expected:?}"
        );
    }
}

#[test]
fn redirects_are_off_when_the_request_says_so() {
    let fixture = Fixture::new();
    let mut request = fixture.request();
    request.follow_redirects = false;
    fetch(&request).expect("download");
    let args = fixture.args();
    assert!(!args.iter().any(|arg| arg == "--location"));
    assert!(!args.iter().any(|arg| arg == "--max-redirs"));
}

#[test]
fn destination_is_passed_as_an_argument() {
    let fixture = Fixture::new();
    fetch(&fixture.request()).expect("download");
    assert!(
        fixture
            .args()
            .iter()
            .any(|arg| arg == fixture.destination.to_str().unwrap())
    );
}

#[test]
fn authorization_is_on_stdin_and_not_in_arguments() {
    let fixture = Fixture::new();
    let mut request = fixture.request();
    request.authorization = Some("secret-token");
    fetch(&request).expect("download");
    assert_eq!(
        fixture.stdin().trim_end(),
        "header = \"Authorization: Bearer secret-token\""
    );
    assert!(
        fixture
            .args()
            .iter()
            .all(|arg| !arg.contains("secret-token"))
    );
}

#[test]
fn authorization_escapes_curl_config_chars() {
    let fixture = Fixture::new();
    let mut request = fixture.request();
    request.authorization = Some("one\\two\"three");
    fetch(&request).expect("download");
    assert_eq!(
        fixture.stdin().trim_end(),
        "header = \"Authorization: Bearer one\\\\two\\\"three\""
    );
}

#[test]
fn failure_removes_the_reserved_file() {
    let fixture = Fixture::new();
    fixture.marker("fail");
    assert_eq!(fetch(&fixture.request()), Err(DownloadError::Failed));
    assert!(!fixture.destination.exists());
}

#[test]
fn a_missing_program_removes_the_reserved_file() {
    let fixture = Fixture::new();
    let missing = fixture.root.join("missing-curl");
    let request = DownloadRequest {
        curl: &missing,
        ..fixture.request()
    };
    assert_eq!(fetch(&request), Err(DownloadError::Start));
    assert!(!fixture.destination.exists());
}

#[test]
fn an_http_url_is_refused_before_curl_starts() {
    let fixture = Fixture::new();
    let mut request = fixture.request();
    request.url = "http://example.test/archive";
    assert_eq!(fetch(&request), Err(DownloadError::InvalidUrl));
    assert!(!fixture.destination.exists());
    assert!(!fixture.root.join("args.txt").exists());
}

#[test]
fn an_empty_https_host_is_refused() {
    let fixture = Fixture::new();
    let mut request = fixture.request();
    request.url = "https://";
    assert_eq!(fetch(&request), Err(DownloadError::InvalidUrl));
}

#[test]
fn zero_limits_are_refused() {
    let fixture = Fixture::new();
    let mut request = fixture.request();
    request.max_bytes = 0;
    assert_eq!(fetch(&request), Err(DownloadError::InvalidLimit));
    request.max_bytes = 1;
    request.max_time_secs = 0;
    assert_eq!(fetch(&request), Err(DownloadError::InvalidLimit));
    assert!(!fixture.destination.exists());
}

#[test]
fn an_invalid_authorization_never_starts_curl() {
    let fixture = Fixture::new();
    for authorization in ["", "first\nsecond", "first\rsecond"] {
        let mut request = fixture.request();
        request.authorization = Some(authorization);
        assert_eq!(fetch(&request), Err(DownloadError::InvalidAuthorization));
    }
    assert!(!fixture.root.join("args.txt").exists());
}

#[test]
fn an_existing_destination_is_untouched() {
    let fixture = Fixture::new();
    std::fs::write(&fixture.destination, b"previous").expect("previous");
    assert_eq!(
        fetch(&fixture.request()),
        Err(DownloadError::DestinationExists)
    );
    assert_eq!(
        std::fs::read(&fixture.destination).expect("read"),
        b"previous"
    );
    assert!(!fixture.root.join("args.txt").exists());
}

#[test]
fn a_parent_that_does_not_exist_is_reported() {
    let fixture = Fixture::new();
    let destination = fixture.root.join("missing").join("download");
    let request = DownloadRequest {
        destination: &destination,
        ..fixture.request()
    };
    assert_eq!(fetch(&request), Err(DownloadError::CreateDestination));
    assert!(!fixture.root.join("args.txt").exists());
}

#[cfg(windows)]
#[test]
fn windows_uses_curl_from_the_system_directory() {
    let path = system_curl();
    assert!(path.ends_with(Path::new("System32").join("curl.exe")));
}

#[cfg(not(windows))]
#[test]
fn unix_uses_curl_from_path() {
    assert_eq!(system_curl(), PathBuf::from("curl"));
}
