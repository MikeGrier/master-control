// Copyright (c) Michael Grier.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::{
    CacheOs, JarPinError, ResolveError, ToolchainPin, cache_jar, load_pin, open_cached_jar,
    reported_build, resolve, resolve_reported, sha256_hex, toolchain_cache_dir,
};

const PINNED_BUILD: &str = "25.0.5.1+2-LTS";
const ARCHIVE_DIGEST: &str = "0c5f4cbd780990d48727d7b65a7be042936548938b286587748f1c71415cf8ee";
const TLC_VERSION: &str = "1.8.0";
const TLC_ASSET: &str = "tla2tools.jar";
const TLC_ASSET_URL: &str =
    "https://github.com/tlaplus/tlaplus/releases/download/v1.8.0/tla2tools.jar";
const TLC_RELEASE_API: &str = "https://api.github.com/repos/tlaplus/tlaplus/releases/tags/v1.8.0";

fn temp_root() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "master-control-jar-cache-{}-{n}",
        std::process::id()
    ));
    std::fs::create_dir_all(&path).expect("temp cache root");
    path
}

fn jar_at(root: &Path, digest: &str) -> PathBuf {
    root.join(digest).join("tla2tools.jar")
}

fn pin() -> ToolchainPin {
    ToolchainPin {
        jdk_build: PINNED_BUILD.to_string(),
        jdk_archive_sha256: ARCHIVE_DIGEST.to_string(),
        tlc_version: TLC_VERSION.to_string(),
        tlc_asset: TLC_ASSET.to_string(),
        tlc_asset_url: TLC_ASSET_URL.to_string(),
        tlc_release_api: TLC_RELEASE_API.to_string(),
    }
}

fn cached_fixture(bytes: &[u8]) -> (PathBuf, ToolchainPin, PathBuf) {
    let root = temp_root();
    let digest = sha256_hex(bytes);
    cache_jar(&root, &digest, bytes).expect("cache");
    let java = root.join("java.exe");
    (root, pin(), java)
}

#[test]
fn matching_bytes_are_stored_under_their_digest() {
    let root = temp_root();
    let bytes = b"tla2tools-fixture";
    let digest = sha256_hex(bytes);
    let path = cache_jar(&root, &digest, bytes).expect("cache");
    assert_eq!(path, jar_at(&root, &digest));
    assert_eq!(std::fs::read(&path).expect("read"), bytes);
}

#[test]
fn cached_path_can_be_opened_again() {
    let root = temp_root();
    let bytes = b"open-again";
    let digest = sha256_hex(bytes);
    let stored = cache_jar(&root, &digest, bytes).expect("cache");
    let opened = open_cached_jar(&root, &digest).expect("open");
    assert_eq!(stored, opened);
}

#[test]
fn storing_the_same_bytes_again_succeeds() {
    let root = temp_root();
    let bytes = b"idempotent";
    let digest = sha256_hex(bytes);
    cache_jar(&root, &digest, bytes).expect("first");
    cache_jar(&root, &digest, bytes).expect("second");
}

#[test]
fn mismatch_writes_nothing() {
    let root = temp_root();
    let bytes = b"not-the-pin";
    let other = sha256_hex(b"different");
    let err = cache_jar(&root, &other, bytes).expect_err("mismatch");
    assert_eq!(err, JarPinError::DigestMismatch);
    assert!(!jar_at(&root, &other).exists());
    assert!(!root.join(&other).join("tla2tools.jar.partial").exists());
}

#[test]
fn mismatch_does_not_replace_a_good_file() {
    let root = temp_root();
    let good = b"good-jar";
    let digest = sha256_hex(good);
    cache_jar(&root, &digest, good).expect("cache");
    let err = cache_jar(&root, &digest, b"tampered").expect_err("tamper");
    assert_eq!(err, JarPinError::DigestMismatch);
    assert_eq!(
        std::fs::read(jar_at(&root, &digest)).expect("still good"),
        good
    );
}

#[test]
fn empty_digest_is_unpinned() {
    let root = temp_root();
    let err = cache_jar(&root, "", b"bytes").expect_err("empty");
    assert_eq!(err, JarPinError::Unpinned);
    assert!(std::fs::read_dir(&root).expect("root").next().is_none());
}

#[test]
fn short_digest_is_unpinned() {
    let err = cache_jar(&temp_root(), "abcd", b"bytes").expect_err("short");
    assert_eq!(err, JarPinError::Unpinned);
}

#[test]
fn uppercase_digest_is_unpinned() {
    let digest = sha256_hex(b"case").to_ascii_uppercase();
    let err = cache_jar(&temp_root(), &digest, b"case").expect_err("upper");
    assert_eq!(err, JarPinError::Unpinned);
}

#[test]
fn non_hex_digest_is_unpinned() {
    let mut digest = sha256_hex(b"hex");
    digest.replace_range(0..1, "g");
    let err = open_cached_jar(&temp_root(), &digest).expect_err("non-hex");
    assert_eq!(err, JarPinError::Unpinned);
}

#[test]
fn missing_file_is_not_a_launch_path() {
    let digest = sha256_hex(b"absent");
    let err = open_cached_jar(&temp_root(), &digest).expect_err("missing");
    assert_eq!(err, JarPinError::Missing);
}

#[test]
fn corrupt_cached_file_is_not_returned() {
    let root = temp_root();
    let digest = sha256_hex(b"expected");
    let dest = jar_at(&root, &digest);
    std::fs::create_dir_all(dest.parent().expect("parent")).expect("dir");
    std::fs::write(&dest, b"corrupt").expect("write");
    let err = open_cached_jar(&root, &digest).expect_err("corrupt");
    assert_eq!(err, JarPinError::DigestMismatch);
}

#[test]
fn windows_cache_uses_local_app_data() {
    let local = Path::new("C:/Users/example/AppData/Local");
    let dir = toolchain_cache_dir(CacheOs::Windows, Some(local), None, None).expect("dir");
    assert_eq!(dir, local.join("master-control").join("toolchain"));
}

#[test]
fn windows_cache_without_local_app_data_is_absent() {
    assert!(toolchain_cache_dir(CacheOs::Windows, None, None, Some(Path::new("/home"))).is_none());
}

#[test]
fn linux_cache_prefers_xdg_cache_home() {
    let xdg = Path::new("/xdg");
    let home = Path::new("/home/user");
    let dir = toolchain_cache_dir(CacheOs::Linux, None, Some(xdg), Some(home)).expect("dir");
    assert_eq!(dir, xdg.join("master-control").join("toolchain"));
}

#[test]
fn linux_cache_ignores_a_relative_xdg_cache_home() {
    let home = Path::new("/home/user");
    let relative = Path::new("relative-cache");
    let empty = Path::new("");
    for xdg in [relative, empty] {
        let dir = toolchain_cache_dir(CacheOs::Linux, None, Some(xdg), Some(home)).expect("dir");
        assert_eq!(
            dir,
            home.join(".cache").join("master-control").join("toolchain")
        );
    }
}

#[test]
fn linux_cache_falls_back_to_home_cache() {
    let home = Path::new("/home/user");
    let dir = toolchain_cache_dir(CacheOs::Linux, None, None, Some(home)).expect("dir");
    assert_eq!(
        dir,
        home.join(".cache").join("master-control").join("toolchain")
    );
}

#[test]
fn matching_absolute_java_and_cached_jar_resolve() {
    let (root, pin, java) = cached_fixture(b"pinned-jar");
    let resolved = resolve_reported(&pin, &java, &root, |path| {
        assert_eq!(path, java);
        Ok(PINNED_BUILD.to_string())
    })
    .expect("resolve");
    assert_eq!(resolved.java, java);
    assert_eq!(resolved.jar, jar_at(&root, &sha256_hex(b"pinned-jar")));
}

#[test]
fn mismatched_jar_digest_is_refused() {
    let (root, pin, java) = cached_fixture(b"pinned-jar");
    let dest = jar_at(&root, &sha256_hex(b"pinned-jar"));
    std::fs::write(&dest, b"tampered").expect("tamper");
    let err = resolve_reported(&pin, &java, &root, |_| Ok(PINNED_BUILD.to_string()))
        .expect_err("mismatch");
    assert_eq!(err, ResolveError::DigestMismatch);
}

#[test]
fn missing_cached_jar_is_not_a_launch_path() {
    let root = temp_root();
    let pin = pin();
    let java = root.join("java.exe");
    let err = resolve_reported(&pin, &java, &root, |_| Ok(PINNED_BUILD.to_string()))
        .expect_err("missing jar");
    assert_eq!(err, ResolveError::MissingJar);
}

#[test]
fn missing_pin_file_is_refused() {
    let path = temp_root().join("absent.json");
    let err = load_pin(&path).expect_err("missing");
    assert_eq!(err, ResolveError::MissingPin);
}

#[test]
fn unpinned_or_broken_pin_file_is_refused() {
    let cases = [
        "not-json",
        r#"{"jdk":{"build":"25.0.5.1+2-LTS","sha256":null},"tlc":{"sha256":"649f217632db06cd5ae2f6e4fc82a0ea0872e6471f7b6b59fe19a3e02db5abdf"}}"#,
        r#"{"jdk":{"build":"25.0.5.1+2-LTS","sha256":""},"tlc":{"sha256":"649f217632db06cd5ae2f6e4fc82a0ea0872e6471f7b6b59fe19a3e02db5abdf"}}"#,
        r#"{"jdk":{"build":"25.0.5.1+2-LTS","sha256":"0c5f4cbd780990d48727d7b65a7be042936548938b286587748f1c71415cf8ee"}}"#,
        r#"{"jdk":{"build":"25.0.5.1+2-LTS","sha256":"0c5f4cbd780990d48727d7b65a7be042936548938b286587748f1c71415cf8ee"},"tlc":{"version":"","asset_url":"https://example.invalid/tla2tools.jar","release_api":"https://example.invalid/release"}}"#,
        r#"{"jdk":{"build":"25.0.5.1+2-LTS","sha256":"0c5f4cbd780990d48727d7b65a7be042936548938b286587748f1c71415cf8ee"},"tlc":{"version":"1.8.0","asset_url":"http://example.invalid/tla2tools.jar","release_api":"https://example.invalid/release"}}"#,
        r#"{"jdk":{"build":"25.0.5.1+2-LTS","sha256":"0c5f4cbd780990d48727d7b65a7be042936548938b286587748f1c71415cf8ee"},"tlc":{"version":"1.8.0","asset_url":"https://example.invalid/tla2tools.jar","release_api":"https://"}}"#,
        r#"{"jdk":{"build":"25.0.5.1+2-LTS","sha256":"abcd"},"tlc":{"sha256":"649f217632db06cd5ae2f6e4fc82a0ea0872e6471f7b6b59fe19a3e02db5abdf"}}"#,
        r#"{"jdk":{"build":"","sha256":"0c5f4cbd780990d48727d7b65a7be042936548938b286587748f1c71415cf8ee"},"tlc":{"sha256":"649f217632db06cd5ae2f6e4fc82a0ea0872e6471f7b6b59fe19a3e02db5abdf"}}"#,
        r#"{"jdk":{"build":"25.0.5.1+2-LTS","sha256":"0C5F4CBD780990D48727D7B65A7BE042936548938B286587748F1C71415CF8EE"},"tlc":{"sha256":"649f217632db06cd5ae2f6e4fc82a0ea0872e6471f7b6b59fe19a3e02db5abdf"}}"#,
    ];
    for body in cases {
        let root = temp_root();
        let path = root.join("pin.json");
        std::fs::write(&path, body).expect("write");
        let err = load_pin(&path).expect_err(body);
        assert_eq!(err, ResolveError::MissingPin);
    }
}

#[test]
fn empty_build_is_a_missing_pin() {
    let (root, mut pin, java) = cached_fixture(b"jar");
    pin.jdk_build.clear();
    let err = resolve_reported(&pin, &java, &root, |_| {
        panic!("an unpinned build was probed")
    })
    .expect_err("empty build");
    assert_eq!(err, ResolveError::MissingPin);
}

#[test]
fn a_relative_cache_root_is_refused() {
    let pin = pin();
    let digest = sha256_hex(b"jar");
    let java = std::env::temp_dir().join("java.exe");
    let cases = [Path::new("cache"), Path::new(""), Path::new(".")];
    for root in cases {
        let err = resolve_reported(&pin, &java, root, |_| {
            panic!("a relative cache root was probed")
        })
        .expect_err("relative root");
        assert_eq!(err, ResolveError::CacheRootNotAbsolute);
        let err = cache_jar(root, &digest, b"jar").expect_err("store");
        assert_eq!(err, JarPinError::CacheRootNotAbsolute);
        let err = open_cached_jar(root, &digest).expect_err("open");
        assert_eq!(err, JarPinError::CacheRootNotAbsolute);
        assert!(!root.join(&digest).exists());
    }
}

#[test]
fn java_on_path_is_not_the_pin() {
    let (root, pin, _java) = cached_fixture(b"jar");
    let err = resolve_reported(&pin, Path::new("java"), &root, |_| {
        panic!("a PATH name was probed")
    })
    .expect_err("path");
    assert_eq!(err, ResolveError::JavaNotAbsolute);
    let err = resolve(&pin, Path::new("java"), &root).expect_err("resolve path");
    assert_eq!(err, ResolveError::JavaNotAbsolute);
}

#[test]
fn absolute_java_reporting_another_build_is_refused() {
    let (root, pin, java) = cached_fixture(b"jar");
    let err = resolve_reported(&pin, &java, &root, |_| Ok("1.8.0".to_string())).expect_err("other");
    assert_eq!(err, ResolveError::BuildMismatch);
}

#[test]
fn installed_java_is_not_checked_against_the_archive_digest() {
    let (root, pin, java) = cached_fixture(b"jar-bytes");
    std::fs::write(&java, b"this-is-not-the-zip").expect("exe");
    let exe_digest = sha256_hex(&std::fs::read(&java).expect("read exe"));
    assert_ne!(exe_digest, pin.jdk_archive_sha256);
    let resolved =
        resolve_reported(&pin, &java, &root, |_| Ok(PINNED_BUILD.to_string())).expect("resolve");
    assert_eq!(resolved.java, java);
}

#[test]
fn a_missing_absolute_java_is_not_a_launch_path() {
    let (root, pin, java) = cached_fixture(b"jar");
    assert!(!java.exists());
    let err = resolve(&pin, &java, &root).expect_err("missing java");
    assert_eq!(err, ResolveError::Probe);
}

#[test]
fn microsoft_version_text_reports_the_pinned_build() {
    let text = "\
openjdk version \"25.0.5.1\" 2026-11-17 LTS
OpenJDK Runtime Environment Microsoft-16142610 (build 25.0.5.1+2-LTS)
OpenJDK 64-Bit Server VM Microsoft-16142610 (build 25.0.5.1+2-LTS, mixed mode, sharing)
";
    assert_eq!(reported_build(text).as_deref(), Some(PINNED_BUILD));
}

#[test]
fn disagreeing_build_lines_are_not_a_build() {
    let text = "\
(build 25.0.5.1+2-LTS)
(build 21.0.1+12-LTS)
";
    assert!(reported_build(text).is_none());
}

#[test]
fn an_empty_build_marker_is_not_a_build() {
    assert!(reported_build("OpenJDK (build )").is_none());
    assert!(reported_build("openjdk version \"25\"").is_none());
}

#[test]
fn the_checked_in_pin_loads() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tlc-toolchain.json");
    let pin = load_pin(&path).expect("pin");
    assert_eq!(pin.jdk_build, PINNED_BUILD);
    assert_eq!(pin.jdk_archive_sha256, ARCHIVE_DIGEST);
    assert_eq!(pin.tlc_version, TLC_VERSION);
    assert_eq!(pin.tlc_asset, TLC_ASSET);
    assert_eq!(pin.tlc_asset_url, TLC_ASSET_URL);
    assert_eq!(pin.tlc_release_api, TLC_RELEASE_API);
}

#[test]
fn a_later_store_is_the_jar_resolve_opens() {
    let root = temp_root();
    let first = b"first-jar";
    let second = b"second-jar";
    cache_jar(&root, &sha256_hex(first), first).expect("first");
    cache_jar(&root, &sha256_hex(second), second).expect("second");
    let java = root.join("java.exe");
    let resolved =
        resolve_reported(&pin(), &java, &root, |_| Ok(PINNED_BUILD.to_string())).expect("resolve");
    assert_eq!(resolved.jar, jar_at(&root, &sha256_hex(second)));
    assert_eq!(std::fs::read(&resolved.jar).expect("read"), second);
}

#[test]
fn a_digest_left_in_the_pin_text_is_not_a_gate() {
    let body = format!(
        r#"{{"jdk":{{"build":"{PINNED_BUILD}","sha256":"{ARCHIVE_DIGEST}"}},"tlc":{{"version":"{TLC_VERSION}","asset":"{TLC_ASSET}","asset_url":"{TLC_ASSET_URL}","release_api":"{TLC_RELEASE_API}","sha256":"649f217632db06cd5ae2f6e4fc82a0ea0872e6471f7b6b59fe19a3e02db5abdf"}}}}"#
    );
    let root = temp_root();
    let path = root.join("pin.json");
    std::fs::write(&path, body).expect("write");
    let loaded = load_pin(&path).expect("leftover digest is not read");
    assert_eq!(loaded, pin());
    let bytes = b"current-not-the-leftover";
    cache_jar(&root, &sha256_hex(bytes), bytes).expect("cache");
    let java = root.join("java.exe");
    let resolved =
        resolve_reported(&loaded, &java, &root, |_| Ok(PINNED_BUILD.to_string())).expect("resolve");
    assert_eq!(resolved.jar, jar_at(&root, &sha256_hex(bytes)));
}

#[test]
fn a_missing_or_corrupt_current_pointer_is_not_a_launch_path() {
    let root = temp_root();
    let java = root.join("java.exe");
    let err = resolve_reported(&pin(), &java, &root, |_| Ok(PINNED_BUILD.to_string()))
        .expect_err("missing pointer");
    assert_eq!(err, ResolveError::MissingJar);
    std::fs::write(root.join("tlc-current"), "not-a-digest").expect("pointer");
    let err = resolve_reported(&pin(), &java, &root, |_| Ok(PINNED_BUILD.to_string()))
        .expect_err("corrupt pointer");
    assert_eq!(err, ResolveError::MissingJar);
    let named = sha256_hex(b"absent");
    std::fs::write(root.join("tlc-current"), &named).expect("pointer");
    let err = resolve_reported(&pin(), &java, &root, |_| Ok(PINNED_BUILD.to_string()))
        .expect_err("pointer without a file");
    assert_eq!(err, ResolveError::MissingJar);
}

#[test]
fn a_rejected_store_does_not_move_the_current_pointer() {
    let root = temp_root();
    let good = b"kept-jar";
    let digest = sha256_hex(good);
    cache_jar(&root, &digest, good).expect("cache");
    let err = cache_jar(&root, &sha256_hex(b"other"), b"rejected").expect_err("mismatch");
    assert_eq!(err, JarPinError::DigestMismatch);
    assert_eq!(
        std::fs::read_to_string(root.join("tlc-current")).expect("pointer"),
        digest
    );
    let java = root.join("java.exe");
    let resolved =
        resolve_reported(&pin(), &java, &root, |_| Ok(PINNED_BUILD.to_string())).expect("resolve");
    assert_eq!(resolved.jar, jar_at(&root, &digest));
}

#[test]
fn a_second_publish_replaces_the_pointer_and_leaves_no_staging_file() {
    let root = temp_root();
    let first = b"first-jar";
    let second = b"second-jar";
    cache_jar(&root, &sha256_hex(first), first).expect("first");
    let next = sha256_hex(second);
    cache_jar(&root, &next, second).expect("second");
    assert_eq!(
        std::fs::read_to_string(root.join("tlc-current")).expect("pointer"),
        next
    );
    let leftover = std::fs::read_dir(&root)
        .expect("cache")
        .filter_map(Result::ok)
        .any(|entry| entry.file_name().to_string_lossy().contains("tlc-current."));
    assert!(!leftover);
}

#[test]
fn macos_cache_uses_library_caches() {
    let home = Path::new("/Users/example");
    let dir = toolchain_cache_dir(CacheOs::Macos, None, None, Some(home)).expect("dir");
    assert_eq!(
        dir,
        home.join("Library")
            .join("Caches")
            .join("master-control")
            .join("toolchain")
    );
}
