// Copyright (c) Michael Grier.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::download::{DownloadError, DownloadRequest, Downloaded};
use crate::toolchain::{ToolchainPin, cache_jar, resolve_reported, sha256_hex};

use super::{InstallJarError, ReleaseAsset, install_jar_with, parse_release};

const ASSET: &str = "tla2tools.jar";
const ASSET_URL: &str = "https://github.com/tlaplus/tlaplus/releases/download/v1.8.0/tla2tools.jar";
const RELEASE_API: &str = "https://api.github.com/repos/tlaplus/tlaplus/releases/tags/v1.8.0";
const BUILD: &str = "25.0.5.1+2-LTS";
const JDK_DIGEST: &str = "0c5f4cbd780990d48727d7b65a7be042936548938b286587748f1c71415cf8ee";

#[derive(Debug, PartialEq, Eq)]
struct Call {
    url: String,
    max_bytes: u64,
    max_time_secs: u64,
    follow_redirects: bool,
    authorization: Option<String>,
}

struct FakeDownload {
    replies: RefCell<VecDeque<Result<Vec<u8>, DownloadError>>>,
    calls: RefCell<Vec<Call>>,
}

impl FakeDownload {
    fn new(replies: impl IntoIterator<Item = Result<Vec<u8>, DownloadError>>) -> Self {
        Self {
            replies: RefCell::new(replies.into_iter().collect()),
            calls: RefCell::new(Vec::new()),
        }
    }

    fn fetch(&self, request: &DownloadRequest<'_>) -> Result<Downloaded, DownloadError> {
        self.calls.borrow_mut().push(Call {
            url: request.url.to_string(),
            max_bytes: request.max_bytes,
            max_time_secs: request.max_time_secs,
            follow_redirects: request.follow_redirects,
            authorization: request.authorization.map(str::to_string),
        });
        let bytes = self
            .replies
            .borrow_mut()
            .pop_front()
            .unwrap_or(Err(DownloadError::Failed))?;
        std::fs::write(request.destination, &bytes).map_err(|_| DownloadError::Failed)?;
        Ok(Downloaded {
            path: request.destination.to_path_buf(),
            sha256: sha256_hex(&bytes),
        })
    }
}

fn root() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "master-control-install-{}-{nanos:x}-{n}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).expect("root");
    root
}

fn assert_resolves(root: &Path, installed: &super::InstalledJar) {
    let resolved = resolve_reported(&pin(), &root.join("java"), root, |_| Ok(BUILD.to_string()))
        .expect("resolve installed jar");
    assert_eq!(resolved.jar, installed.path);
}

fn pin() -> ToolchainPin {
    ToolchainPin {
        jdk_build: BUILD.to_string(),
        jdk_archive_sha256: JDK_DIGEST.to_string(),
        tlc_version: "1.8.0".to_string(),
        tlc_asset: ASSET.to_string(),
        tlc_asset_url: ASSET_URL.to_string(),
        tlc_release_api: RELEASE_API.to_string(),
    }
}

fn metadata(digest: &str) -> Vec<u8> {
    format!(
        r#"{{"assets":[{{"name":"{ASSET}","browser_download_url":"{ASSET_URL}","digest":"sha256:{digest}"}}]}}"#
    )
    .into_bytes()
}

#[test]
fn release_selects_the_pinned_asset_and_digest() {
    let digest = sha256_hex(b"jar");
    let asset =
        parse_release(&String::from_utf8(metadata(&digest)).unwrap(), &pin()).expect("asset");
    assert_eq!(asset, ReleaseAsset { digest });
}

#[test]
fn missing_assets_are_not_a_release() {
    for text in [
        "not-json",
        "{}",
        r#"{"assets":null}"#,
        r#"{"assets":[]}"#,
        r#"{"assets":[{"name":"other.jar"}]}"#,
    ] {
        let error = parse_release(text, &pin()).expect_err(text);
        assert!(matches!(
            error,
            InstallJarError::ReleaseMetadata | InstallJarError::MissingAsset
        ));
    }
}

#[test]
fn a_duplicate_pinned_asset_is_refused() {
    let digest = sha256_hex(b"jar");
    let text = format!(
        r#"{{"assets":[{{"name":"{ASSET}","browser_download_url":"{ASSET_URL}","digest":"sha256:{digest}"}},{{"name":"{ASSET}","browser_download_url":"{ASSET_URL}","digest":"sha256:{digest}"}}]}}"#
    );
    assert_eq!(
        parse_release(&text, &pin()),
        Err(InstallJarError::DuplicateAsset)
    );
}

#[test]
fn a_release_asset_at_another_url_is_refused() {
    let text = format!(
        r#"{{"assets":[{{"name":"{ASSET}","browser_download_url":"https://example.invalid/other.jar","digest":"sha256:{}"}}]}}"#,
        sha256_hex(b"jar")
    );
    assert_eq!(
        parse_release(&text, &pin()),
        Err(InstallJarError::AssetUrlMismatch)
    );
}

#[test]
fn malformed_release_digests_are_refused() {
    for digest in [
        "".to_string(),
        sha256_hex(b"no-prefix"),
        format!("sha1:{}", sha256_hex(b"wrong")),
        format!("sha256:{}", "0".repeat(63)),
        format!("sha256:{}", "0".repeat(65)),
        format!("sha256:{}", "A".repeat(64)),
        format!("sha256:{}", "g".repeat(64)),
    ] {
        let text = format!(
            r#"{{"assets":[{{"name":"{ASSET}","browser_download_url":"{ASSET_URL}","digest":"{digest}"}}]}}"#
        );
        assert_eq!(
            parse_release(&text, &pin()),
            Err(InstallJarError::InvalidDigest),
            "{digest}"
        );
    }
}

#[test]
fn a_cached_jar_is_reused_and_its_missing_pointer_is_repaired() {
    let root = root();
    let bytes = b"cached jar";
    let digest = sha256_hex(bytes);
    cache_jar(&root, &digest, bytes).expect("cache");
    std::fs::remove_file(root.join("tlc-current")).expect("remove pointer");
    let fake = FakeDownload::new([Ok(metadata(&digest))]);
    let installed =
        install_jar_with(&pin(), &root, None, &|request| fake.fetch(request)).expect("install");
    assert_eq!(installed.digest, digest);
    assert!(!installed.downloaded);
    assert_eq!(std::fs::read(&installed.path).expect("jar"), bytes);
    assert_resolves(&root, &installed);
    assert_eq!(
        std::fs::read_to_string(root.join("tlc-current")).expect("pointer"),
        digest
    );
    assert_eq!(fake.calls.borrow().len(), 1);
}

#[test]
fn a_new_jar_is_downloaded_then_published() {
    let root = root();
    let bytes = b"new jar";
    let digest = sha256_hex(bytes);
    let fake = FakeDownload::new([Ok(metadata(&digest)), Ok(bytes.to_vec())]);
    let installed = install_jar_with(&pin(), &root, Some("token"), &|request| fake.fetch(request))
        .expect("install");
    assert_eq!(installed.digest, digest);
    assert!(installed.downloaded);
    assert_eq!(std::fs::read(&installed.path).expect("jar"), bytes);
    assert_resolves(&root, &installed);
    let calls = fake.calls.borrow();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].url, RELEASE_API);
    assert_eq!(calls[0].authorization.as_deref(), Some("token"));
    assert!(!calls[0].follow_redirects);
    assert_eq!(calls[0].max_bytes, 1024 * 1024);
    assert_eq!(calls[0].max_time_secs, 60);
    assert_eq!(calls[1].url, ASSET_URL);
    assert_eq!(calls[1].authorization, None);
    assert!(calls[1].follow_redirects);
    assert_eq!(calls[1].max_bytes, 64 * 1024 * 1024);
    assert_eq!(calls[1].max_time_secs, 10 * 60);
}

#[test]
fn a_token_is_not_sent_to_a_non_github_release_api() {
    let root = root();
    let bytes = b"new jar";
    let digest = sha256_hex(bytes);
    let mut pin = pin();
    pin.tlc_release_api = "https://releases.example.test/v1.8.0".to_string();
    let fake = FakeDownload::new([Ok(metadata(&digest)), Ok(bytes.to_vec())]);
    install_jar_with(&pin, &root, Some("token"), &|request| fake.fetch(request)).expect("install");
    assert!(
        fake.calls
            .borrow()
            .iter()
            .all(|call| call.authorization.is_none())
    );
}

#[test]
fn metadata_and_bytes_are_read_once_more_after_a_mismatch() {
    let root = root();
    let first = b"first";
    let second = b"second";
    let second_digest = sha256_hex(second);
    let fake = FakeDownload::new([
        Ok(metadata(&sha256_hex(first))),
        Ok(second.to_vec()),
        Ok(metadata(&second_digest)),
        Ok(second.to_vec()),
    ]);
    let installed = install_jar_with(&pin(), &root, None, &|request| fake.fetch(request))
        .expect("install after moving release");
    assert_eq!(installed.digest, second_digest);
    assert_eq!(std::fs::read(&installed.path).expect("jar"), second);
    assert_resolves(&root, &installed);
    assert_eq!(fake.calls.borrow().len(), 4);
}

#[test]
fn a_stable_digest_mismatch_fails_and_keeps_the_old_current_jar() {
    let root = root();
    let old = b"old";
    let old_digest = sha256_hex(old);
    cache_jar(&root, &old_digest, old).expect("old cache");
    let expected = sha256_hex(b"expected");
    let fake = FakeDownload::new([
        Ok(metadata(&expected)),
        Ok(b"wrong-one".to_vec()),
        Ok(metadata(&expected)),
        Ok(b"wrong-two".to_vec()),
    ]);
    assert_eq!(
        install_jar_with(&pin(), &root, None, &|request| fake.fetch(request)),
        Err(InstallJarError::Store(
            crate::toolchain::JarPinError::DigestMismatch
        ))
    );
    assert_eq!(
        std::fs::read_to_string(root.join("tlc-current")).expect("pointer"),
        old_digest
    );
    assert_eq!(
        std::fs::read(root.join(&old_digest).join(ASSET)).expect("old jar"),
        old
    );
}

#[test]
fn a_download_failure_leaves_the_old_current_jar() {
    let root = root();
    let old = b"old";
    let old_digest = sha256_hex(old);
    cache_jar(&root, &old_digest, old).expect("old cache");
    let fake = FakeDownload::new([
        Ok(metadata(&sha256_hex(b"new"))),
        Err(DownloadError::Failed),
    ]);
    assert_eq!(
        install_jar_with(&pin(), &root, None, &|request| fake.fetch(request)),
        Err(InstallJarError::Download(DownloadError::Failed))
    );
    assert_eq!(
        std::fs::read_to_string(root.join("tlc-current")).expect("pointer"),
        old_digest
    );
}

#[test]
fn relative_cache_root_is_refused_without_downloading() {
    let fake = FakeDownload::new([]);
    assert_eq!(
        install_jar_with(&pin(), Path::new("relative"), None, &|request| fake
            .fetch(request)),
        Err(InstallJarError::InvalidCacheRoot)
    );
    assert!(fake.calls.borrow().is_empty());
}

#[test]
fn invalid_pin_is_refused_without_downloading() {
    let root = root();
    let fake = FakeDownload::new([]);
    let mut invalid = pin();
    invalid.tlc_asset.clear();
    assert_eq!(
        install_jar_with(&invalid, &root, None, &|request| fake.fetch(request)),
        Err(InstallJarError::InvalidPin)
    );
    assert!(fake.calls.borrow().is_empty());
}

#[test]
fn a_release_download_failure_is_reported() {
    let fake = FakeDownload::new([Err(DownloadError::Start)]);
    assert_eq!(
        install_jar_with(&pin(), &root(), None, &|request| fake.fetch(request)),
        Err(InstallJarError::Download(DownloadError::Start))
    );
}

#[test]
fn an_install_removes_only_stale_download_staging() {
    let root = root();
    let stale = root.join("toolchain-download.stale.partial");
    let fresh = root.join("toolchain-download.fresh.partial");
    let unrelated = root.join("keep.partial");
    std::fs::write(&stale, b"stale").expect("stale");
    std::fs::write(&fresh, b"fresh").expect("fresh");
    std::fs::write(&unrelated, b"keep").expect("unrelated");
    let times = std::fs::FileTimes::new().set_modified(
        std::time::SystemTime::now()
            - std::time::Duration::from_secs(super::STALE_STAGING_SECS + 1),
    );
    std::fs::File::options()
        .write(true)
        .open(&stale)
        .expect("open stale")
        .set_times(times)
        .expect("set stale time");
    let fake = FakeDownload::new([Err(DownloadError::Failed)]);
    assert_eq!(
        install_jar_with(&pin(), &root, None, &|request| fake.fetch(request)),
        Err(InstallJarError::Download(DownloadError::Failed))
    );
    assert!(!stale.exists());
    assert!(fresh.exists());
    assert!(unrelated.exists());
}
