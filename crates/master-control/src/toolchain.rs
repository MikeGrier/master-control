// Copyright (c) Michael Grier.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

const SHA256_HEX_LEN: usize = 64;
const JAR_FILE_NAME: &str = "tla2tools.jar";
const TLC_CURRENT: &str = "tlc-current";
const JAVA_VERSION_ARG: &str = "-version";
const BUILD_PREFIX: &str = "(build ";
const JAVA_PROBE_WAIT: Duration = Duration::from_secs(5);
const JAVA_PROBE_POLL: Duration = Duration::from_millis(20);

/// Which host convention `toolchain_cache_dir` applies. The running host is
/// selected by `user_toolchain_cache`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheOs {
    Windows,
    Macos,
    Linux,
}

#[derive(Debug, PartialEq, Eq)]
pub enum JarPinError {
    Unpinned,
    DigestMismatch,
    Missing,
    Store,
    CacheRootNotAbsolute,
}

impl std::fmt::Display for JarPinError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unpinned => write!(f, "tla2tools.jar digest is not 64 lowercase hex digits"),
            Self::DigestMismatch => write!(f, "tla2tools.jar digest does not match"),
            Self::Missing => write!(f, "tla2tools.jar is not in the cache"),
            Self::Store => write!(f, "tla2tools.jar could not be stored"),
            Self::CacheRootNotAbsolute => write!(f, "cache root is not absolute"),
        }
    }
}

impl std::error::Error for JarPinError {}

pub fn sha256_hex(bytes: &[u8]) -> String {
    encode_hex(Sha256::digest(bytes).as_slice())
}

/// Cache directory for pinned toolchain files.
///
/// The digest is a directory name under this root, so two pins cannot share a
/// file. A reader refuses bytes that do not hash to that name.
pub fn toolchain_cache_dir(
    os: CacheOs,
    local_app_data: Option<&Path>,
    xdg_cache: Option<&Path>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    let base = match os {
        CacheOs::Windows => local_app_data?.to_path_buf(),
        CacheOs::Macos => home?.join("Library").join("Caches"),
        CacheOs::Linux => match xdg_cache {
            Some(dir) if linux_absolute(dir) => dir.to_path_buf(),
            _ => home?.join(".cache"),
        },
    };
    Some(base.join("master-control").join("toolchain"))
}

/// A Linux cache root is absolute when its first component is the root
/// directory. An empty or relative value is not a cache root.
fn linux_absolute(path: &Path) -> bool {
    path.components().next() == Some(std::path::Component::RootDir)
}

/// A pin the resolver can enforce. The JDK digest identifies the archive.
/// It is not the digest of `java.exe`. The TLC fields name the release a
/// download uses. They are not a jar digest, and resolve does not compare
/// them to the cached file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolchainPin {
    pub jdk_build: String,
    pub jdk_archive_sha256: String,
    pub tlc_version: String,
    pub tlc_asset: String,
    pub tlc_asset_url: String,
    pub tlc_release_api: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedToolchain {
    pub java: PathBuf,
    pub jar: PathBuf,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ResolveError {
    MissingPin,
    JavaNotAbsolute,
    BuildMismatch,
    DigestMismatch,
    MissingJar,
    CacheRootNotAbsolute,
    Probe,
}

impl std::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingPin => write!(f, "toolchain pin is missing"),
            Self::JavaNotAbsolute => write!(f, "java path is not absolute"),
            Self::BuildMismatch => write!(f, "java build is not the pin"),
            Self::DigestMismatch => write!(f, "tla2tools.jar digest does not match"),
            Self::MissingJar => write!(f, "tla2tools.jar is not in the cache"),
            Self::CacheRootNotAbsolute => write!(f, "cache root is not absolute"),
            Self::Probe => write!(f, "java build could not be read"),
        }
    }
}

impl std::error::Error for ResolveError {}

/// Read the pin. A missing file, a field that is not there, or a digest that
/// is not 64 lowercase hex digits is not a pin a launch may use.
pub fn load_pin(path: &Path) -> Result<ToolchainPin, ResolveError> {
    let text = std::fs::read_to_string(path).map_err(|_| ResolveError::MissingPin)?;
    parse_pin(&text)
}

/// Read a pin from text. A missing JDK field, a JDK digest that is not 64
/// lowercase hex digits, an empty TLC version or asset, or a TLC URL that is not
/// `https` is not a pin a launch may use. A TLC digest in the text is not
/// read.
pub fn parse_pin(text: &str) -> Result<ToolchainPin, ResolveError> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|_| ResolveError::MissingPin)?;
    let jdk_build = value["jdk"]["build"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_string();
    let jdk_archive_sha256 = value["jdk"]["sha256"].as_str().unwrap_or("");
    let tlc = &value["tlc"];
    let tlc_version = tlc["version"].as_str().unwrap_or("").trim().to_string();
    let tlc_asset = tlc["asset"].as_str().unwrap_or("").trim().to_string();
    let tlc_asset_url = tlc["asset_url"].as_str().unwrap_or("").trim().to_string();
    let tlc_release_api = tlc["release_api"].as_str().unwrap_or("").trim().to_string();
    if jdk_build.is_empty()
        || require_digest(jdk_archive_sha256).is_err()
        || tlc_version.is_empty()
        || tlc_asset.is_empty()
        || !is_https_url(&tlc_asset_url)
        || !is_https_url(&tlc_release_api)
    {
        return Err(ResolveError::MissingPin);
    }
    Ok(ToolchainPin {
        jdk_build,
        jdk_archive_sha256: jdk_archive_sha256.to_string(),
        tlc_version,
        tlc_asset,
        tlc_asset_url,
        tlc_release_api,
    })
}

fn is_https_url(value: &str) -> bool {
    value
        .strip_prefix("https://")
        .is_some_and(|rest| !rest.is_empty())
}

/// Resolve `java` and the cached jar. `java` and `cache_root` must already be
/// absolute paths. A relative cache root is refused; it is not rewritten.
/// `PATH` is not consulted. The archive digest is required to be pinned and is
/// not compared to the executable: that digest identifies the zip. The jar is
/// the one the last successful store recorded. Its bytes are checked against
/// that recorded digest, not against a digest in the pin.
pub fn resolve(
    pin: &ToolchainPin,
    java: &Path,
    cache_root: &Path,
) -> Result<ResolvedToolchain, ResolveError> {
    resolve_with_overlay(pin, java, cache_root, &[])
}

/// Resolve `java` the way [`resolve`] does, and probe it with `env`.
///
/// `env` is the child overlay the launch will use. It is not applied to this
/// process. An empty overlay is [`resolve`].
pub fn resolve_with_overlay(
    pin: &ToolchainPin,
    java: &Path,
    cache_root: &Path,
    env: &[(OsString, OsString)],
) -> Result<ResolvedToolchain, ResolveError> {
    resolve_reported(pin, java, cache_root, |path| probe_java(path, env))
}

pub(crate) fn resolve_reported(
    pin: &ToolchainPin,
    java: &Path,
    cache_root: &Path,
    probe: impl FnOnce(&Path) -> Result<String, ResolveError>,
) -> Result<ResolvedToolchain, ResolveError> {
    if pin.jdk_build.is_empty()
        || require_digest(&pin.jdk_archive_sha256).is_err()
        || pin.tlc_version.is_empty()
        || pin.tlc_asset.is_empty()
        || !is_https_url(&pin.tlc_asset_url)
        || !is_https_url(&pin.tlc_release_api)
    {
        return Err(ResolveError::MissingPin);
    }
    if !java.is_absolute() {
        return Err(ResolveError::JavaNotAbsolute);
    }
    if !cache_root.is_absolute() {
        return Err(ResolveError::CacheRootNotAbsolute);
    }
    let reported = probe(java)?;
    if reported != pin.jdk_build {
        return Err(ResolveError::BuildMismatch);
    }
    let digest = read_current_digest(cache_root).map_err(map_jar_error)?;
    let jar = open_cached_jar(cache_root, &digest).map_err(map_jar_error)?;
    Ok(ResolvedToolchain {
        java: java.to_path_buf(),
        jar,
    })
}

fn map_jar_error(err: JarPinError) -> ResolveError {
    match err {
        JarPinError::Unpinned => ResolveError::MissingPin,
        JarPinError::DigestMismatch => ResolveError::DigestMismatch,
        JarPinError::Missing | JarPinError::Store => ResolveError::MissingJar,
        JarPinError::CacheRootNotAbsolute => ResolveError::CacheRootNotAbsolute,
    }
}

fn probe_java(java: &Path, env: &[(OsString, OsString)]) -> Result<String, ResolveError> {
    #[cfg(test)]
    let _stop_tests = crate::containment::stop_slot_test_lock();
    let mut containment =
        crate::containment::Containment::create(crate::containment::Policy::foreground())
            .map_err(|_| ResolveError::Probe)?;
    let mut command = Command::new(java);
    command
        .arg(JAVA_VERSION_ARG)
        .envs(env.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Reserved before spawn. The probe is in its own tree, so a console stop
    // does not reach it unless this handler kills that tree. The guard is
    // held through the wait and the pipe readers. A claimed stop is
    // cancellation: the child's status does not authorize a launch.
    let stop = containment
        .reserve_foreground_stop()
        .ok_or(ResolveError::Probe)?;
    // The probe child is in its own group before exec, so a timeout can kill
    // a descendant that inherited a pipe and not this process's group.
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(|| crate::containment::enter_own_process_group());
    }
    // Suspended until add returns. A failed add does not resume the process.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_SUSPENDED;
        command.creation_flags(CREATE_SUSPENDED);
    }
    let mut child = command.spawn().map_err(|_| ResolveError::Probe)?;
    if containment.add(child.id()).is_err() {
        crate::containment::kill_unrecorded_group(child.id());
        let _ = child.kill();
        let _ = child.wait();
        drop(containment);
        drop(stop);
        return Err(ResolveError::Probe);
    }
    // The child's pre_exec exchange updates the child's copy of the slot,
    // not this process. Publish only after add succeeds, and hold the guard
    // through the wait. A stop claimed while the group was unnamed is applied
    // by that publish.
    #[cfg(unix)]
    if let Ok(pgid) = i32::try_from(child.id()) {
        stop.publish_group(pgid);
    }
    #[cfg(windows)]
    if !crate::containment::resume_member_unless_stopped(&mut containment, child.id()) {
        let _ = child.kill();
        let _ = child.wait();
        drop(containment);
        drop(stop);
        return Err(ResolveError::Probe);
    }
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let started = Instant::now();
    let out_buf = Mutex::new(Vec::new());
    let err_buf = Mutex::new(Vec::new());
    let out_done = AtomicBool::new(stdout.is_none());
    let err_done = AtomicBool::new(stderr.is_none());
    let status = match std::thread::scope(|scope| {
        if let Some(mut pipe) = stdout {
            let buf = &out_buf;
            let done = &out_done;
            scope.spawn(move || {
                let mut local = Vec::new();
                let _ = pipe.read_to_end(&mut local);
                *buf.lock().unwrap_or_else(|err| err.into_inner()) = local;
                done.store(true, Ordering::Release);
            });
        }
        if let Some(mut pipe) = stderr {
            let buf = &err_buf;
            let done = &err_done;
            scope.spawn(move || {
                let mut local = Vec::new();
                let _ = pipe.read_to_end(&mut local);
                *buf.lock().unwrap_or_else(|err| err.into_inner()) = local;
                done.store(true, Ordering::Release);
            });
        }
        loop {
            if started.elapsed() >= JAVA_PROBE_WAIT {
                let _ = containment.kill_tree();
                let _ = child.kill();
                let _ = child.wait();
                return Err(ResolveError::Probe);
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    // The deadline still covers collection. A descendant that
                    // kept a write end open is killed rather than waited on
                    // past the deadline. Text gathered after that kill does
                    // not authorize a launch.
                    while started.elapsed() < JAVA_PROBE_WAIT
                        && (!out_done.load(Ordering::Acquire) || !err_done.load(Ordering::Acquire))
                    {
                        std::thread::sleep(JAVA_PROBE_POLL);
                    }
                    if !out_done.load(Ordering::Acquire) || !err_done.load(Ordering::Acquire) {
                        let _ = containment.kill_tree();
                        return Err(ResolveError::Probe);
                    }
                    return Ok(status);
                }
                Ok(None) => std::thread::sleep(JAVA_PROBE_POLL),
                Err(_) => {
                    let _ = containment.kill_tree();
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(ResolveError::Probe);
                }
            }
        }
    }) {
        Ok(status) => status,
        Err(error) => {
            drop(containment);
            drop(stop);
            return Err(error);
        }
    };
    // The claim is read before the guard drops: drop resets the phase.
    // Containment drops first, so its tree is dead before the guard restores
    // the previous disposition. A signal after that restore does not leave a
    // live descendant. On Windows the guard holds a job-handle clone, so the
    // kernel kill-on-close runs when the guard drops, still before the text
    // is read.
    let stopped = stop.finish_wait();
    if stopped {
        let _ = containment.kill_tree();
    }
    drop(containment);
    drop(stop);
    if stopped {
        return Err(ResolveError::Probe);
    }
    if !status.success() {
        return Err(ResolveError::Probe);
    }
    let mut text = String::new();
    if let Ok(out) = String::from_utf8(out_buf.into_inner().unwrap_or_else(|err| err.into_inner()))
    {
        text.push_str(&out);
    }
    if let Ok(err) = String::from_utf8(err_buf.into_inner().unwrap_or_else(|err| err.into_inner()))
    {
        text.push_str(&err);
    }
    reported_build(&text).ok_or(ResolveError::BuildMismatch)
}

/// Build id after `(build `. The VM line keeps extra fields in the same
/// parentheses (`25.0.5.1+2-LTS, mixed mode, sharing`); the id stops at the
/// first comma, whitespace, or closing parenthesis.
fn reported_build(text: &str) -> Option<String> {
    let mut found = None;
    for line in text.lines() {
        let Some(start) = line.find(BUILD_PREFIX) else {
            continue;
        };
        let rest = &line[start + BUILD_PREFIX.len()..];
        let end = rest
            .find(|c: char| c == ',' || c == ')' || c.is_whitespace())
            .unwrap_or(rest.len());
        let build = &rest[..end];
        if build.is_empty() {
            return None;
        }
        match &found {
            None => found = Some(build.to_string()),
            Some(previous) if previous == build => {}
            Some(_) => return None,
        }
    }
    found
}

pub fn user_toolchain_cache() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let xdg = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    toolchain_cache_dir(
        host_cache_os(),
        local.as_deref(),
        xdg.as_deref(),
        home.as_deref(),
    )
}

fn host_cache_os() -> CacheOs {
    if cfg!(target_os = "windows") {
        CacheOs::Windows
    } else if cfg!(target_os = "macos") {
        CacheOs::Macos
    } else {
        CacheOs::Linux
    }
}

/// Store `bytes` only when they hash to `expected_sha256`. A mismatch leaves
/// the cache unchanged, including the recorded current digest. A digest that
/// is not 64 lowercase hex digits stores nothing. A successful store records
/// that digest as the jar a launch opens.
pub fn cache_jar(
    cache_root: &Path,
    expected_sha256: &str,
    bytes: &[u8],
) -> Result<PathBuf, JarPinError> {
    require_absolute_cache_root(cache_root)?;
    let expected = require_digest(expected_sha256)?;
    if sha256_hex(bytes) != expected {
        return Err(JarPinError::DigestMismatch);
    }
    let dir = cache_root.join(&expected);
    std::fs::create_dir_all(&dir).map_err(|_| JarPinError::Store)?;
    let dest = dir.join(JAR_FILE_NAME);
    if cached_matches(&dest, &expected) {
        return publish_current(cache_root, &expected, dest);
    }
    let partial = dir.join(staging_name());
    if std::fs::write(&partial, bytes).is_err() {
        return Err(JarPinError::Store);
    }
    if cached_matches(&dest, &expected) {
        let _ = std::fs::remove_file(&partial);
        return publish_current(cache_root, &expected, dest);
    }
    // A private staging file, never a shared `.partial`. An already-valid
    // destination is left in place: unlinking it opens a window where a
    // reader sees the jar missing. A destination that is absent is published
    // by rename. A rename that loses to another publisher rechecks the
    // destination rather than deleting it.
    if !dest.exists() && std::fs::rename(&partial, &dest).is_ok() {
        let opened = open_cached_jar(cache_root, &expected)?;
        return publish_current(cache_root, &expected, opened);
    }
    let _ = std::fs::remove_file(&partial);
    if cached_matches(&dest, &expected) {
        return publish_current(cache_root, &expected, dest);
    }
    Err(JarPinError::Store)
}

fn publish_current(cache_root: &Path, digest: &str, dest: PathBuf) -> Result<PathBuf, JarPinError> {
    // A direct write truncates the last good pointer before the replacement
    // is complete. A reader in that window sees an empty or partial digest.
    let staging = cache_root.join(current_staging_name());
    if std::fs::write(&staging, digest).is_err() {
        let _ = std::fs::remove_file(&staging);
        return Err(JarPinError::Store);
    }
    let pointer = cache_root.join(TLC_CURRENT);
    if std::fs::rename(&staging, &pointer).is_err() {
        let _ = std::fs::remove_file(&staging);
        return Err(JarPinError::Store);
    }
    Ok(dest)
}

fn current_staging_name() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{TLC_CURRENT}.{}.{n}.partial", std::process::id())
}

fn read_current_digest(cache_root: &Path) -> Result<String, JarPinError> {
    let text =
        std::fs::read_to_string(cache_root.join(TLC_CURRENT)).map_err(|_| JarPinError::Missing)?;
    require_digest(text.trim()).map_err(|_| JarPinError::Missing)
}

fn staging_name() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("tla2tools.jar.{}.{n}.partial", std::process::id())
}

fn cached_matches(dest: &Path, expected: &str) -> bool {
    std::fs::read(dest)
        .ok()
        .is_some_and(|bytes| sha256_hex(&bytes) == expected)
}

/// Return the cached jar only when the cache root is absolute and the jar
/// bytes hash to `expected_sha256`. A relative root is refused. It is not
/// rewritten into an absolute path. A digest that is not 64 lowercase hex
/// digits, a missing file, or a digest mismatch is not a path a launch may use.
pub fn open_cached_jar(cache_root: &Path, expected_sha256: &str) -> Result<PathBuf, JarPinError> {
    require_absolute_cache_root(cache_root)?;
    let expected = require_digest(expected_sha256)?;
    let dest = cache_root.join(&expected).join(JAR_FILE_NAME);
    let bytes = std::fs::read(&dest).map_err(|_| JarPinError::Missing)?;
    if sha256_hex(&bytes) != expected {
        return Err(JarPinError::DigestMismatch);
    }
    Ok(dest)
}

fn require_absolute_cache_root(cache_root: &Path) -> Result<(), JarPinError> {
    if cache_root.is_absolute() {
        Ok(())
    } else {
        Err(JarPinError::CacheRootNotAbsolute)
    }
}

fn require_digest(expected_sha256: &str) -> Result<String, JarPinError> {
    if expected_sha256.len() != SHA256_HEX_LEN || !expected_sha256.bytes().all(is_lower_hex) {
        return Err(JarPinError::Unpinned);
    }
    Ok(expected_sha256.to_string())
}

fn is_lower_hex(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

pub(crate) fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests;
