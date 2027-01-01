// Copyright (c) Michael Grier.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::download::{DownloadError, DownloadRequest, Downloaded, fetch, system_curl};
use crate::toolchain::{JarPinError, ToolchainPin, cache_jar, open_cached_jar, sha256_hex};

const RELEASE_MAX_BYTES: u64 = 1024 * 1024;
const RELEASE_MAX_TIME_SECS: u64 = 60;
const JAR_MAX_BYTES: u64 = 64 * 1024 * 1024;
const JAR_MAX_TIME_SECS: u64 = 10 * 60;
const SHA256_PREFIX: &str = "sha256:";
const STAGING_PREFIX: &str = "toolchain-download";
const STALE_STAGING_SECS: u64 = 24 * 60 * 60;

#[derive(Debug, PartialEq, Eq)]
pub struct InstalledJar {
    pub path: PathBuf,
    pub digest: String,
    pub downloaded: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum InstallJarError {
    InvalidPin,
    InvalidCacheRoot,
    ReleaseMetadata,
    MissingAsset,
    AssetUrlMismatch,
    DuplicateAsset,
    InvalidDigest,
    Download(DownloadError),
    Store(JarPinError),
    Read,
}

impl std::fmt::Display for InstallJarError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidPin => write!(f, "toolchain pin is invalid for install"),
            Self::InvalidCacheRoot => write!(f, "cache root is not absolute"),
            Self::ReleaseMetadata => write!(f, "release metadata could not be read"),
            Self::MissingAsset => write!(f, "release asset is missing"),
            Self::AssetUrlMismatch => write!(f, "release asset URL is not the pin"),
            Self::DuplicateAsset => write!(f, "release contains duplicate asset"),
            Self::InvalidDigest => write!(f, "release asset digest is invalid"),
            Self::Download(error) => write!(f, "{error}"),
            Self::Store(error) => write!(f, "{error}"),
            Self::Read => write!(f, "downloaded file could not be read"),
        }
    }
}

impl std::error::Error for InstallJarError {}

#[derive(Debug, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub digest: String,
}

type Downloader<'a> = dyn Fn(&DownloadRequest<'_>) -> Result<Downloaded, DownloadError> + 'a;

/// Install the TLC jar named by `pin` and make it the current cached jar.
///
/// The cache digest is not read from the pin. The GitHub release is consulted
/// for the bytes it publishes now, then those bytes are passed through
/// `cache_jar`, which is the only publication path.
pub fn install_jar(
    pin: &ToolchainPin,
    cache_root: &Path,
    github_token: Option<&str>,
) -> Result<InstalledJar, InstallJarError> {
    install_jar_with(pin, cache_root, github_token, &fetch)
}

fn install_jar_with(
    pin: &ToolchainPin,
    cache_root: &Path,
    github_token: Option<&str>,
    download: &Downloader<'_>,
) -> Result<InstalledJar, InstallJarError> {
    validate_request(pin, cache_root)?;
    let metadata_token = if is_github_api_url(&pin.tlc_release_api) {
        github_token
    } else {
        None
    };
    let mut asset = fetch_asset(pin, cache_root, metadata_token, download)?;
    if let Ok(path) = open_cached_jar(cache_root, &asset.digest) {
        let bytes = std::fs::read(&path).map_err(|_| InstallJarError::Read)?;
        let path = cache_jar(cache_root, &asset.digest, &bytes).map_err(InstallJarError::Store)?;
        return Ok(InstalledJar {
            path,
            digest: asset.digest,
            downloaded: false,
        });
    }
    let mut bytes = fetch_jar(pin, cache_root, download)?;
    if sha256_hex(&bytes) != asset.digest {
        asset = fetch_asset(pin, cache_root, metadata_token, download)?;
        bytes = fetch_jar(pin, cache_root, download)?;
    }
    if sha256_hex(&bytes) != asset.digest {
        return Err(InstallJarError::Store(JarPinError::DigestMismatch));
    }
    let path = cache_jar(cache_root, &asset.digest, &bytes).map_err(InstallJarError::Store)?;
    Ok(InstalledJar {
        path,
        digest: asset.digest,
        downloaded: true,
    })
}

fn validate_request(pin: &ToolchainPin, cache_root: &Path) -> Result<(), InstallJarError> {
    if !cache_root.is_absolute() {
        return Err(InstallJarError::InvalidCacheRoot);
    }
    if pin.tlc_asset.is_empty()
        || !is_https_url(&pin.tlc_asset_url)
        || !is_https_url(&pin.tlc_release_api)
    {
        return Err(InstallJarError::InvalidPin);
    }
    std::fs::create_dir_all(cache_root).map_err(|_| InstallJarError::Store(JarPinError::Store))?;
    remove_stale_staging(cache_root)
}

fn fetch_asset(
    pin: &ToolchainPin,
    cache_root: &Path,
    github_token: Option<&str>,
    download: &Downloader<'_>,
) -> Result<ReleaseAsset, InstallJarError> {
    let destination = staging_path(cache_root);
    let result = download(&DownloadRequest {
        curl: &system_curl(),
        url: &pin.tlc_release_api,
        destination: &destination,
        max_bytes: RELEASE_MAX_BYTES,
        max_time_secs: RELEASE_MAX_TIME_SECS,
        follow_redirects: false,
        authorization: github_token,
    })
    .map_err(InstallJarError::Download);
    match result {
        Ok(_) => {
            let metadata =
                std::fs::read_to_string(&destination).map_err(|_| InstallJarError::ReleaseMetadata);
            let _ = std::fs::remove_file(&destination);
            parse_release(&metadata?, pin)
        }
        Err(error) => Err(error),
    }
}

fn fetch_jar(
    pin: &ToolchainPin,
    cache_root: &Path,
    download: &Downloader<'_>,
) -> Result<Vec<u8>, InstallJarError> {
    let destination = staging_path(cache_root);
    download(&DownloadRequest {
        curl: &system_curl(),
        url: &pin.tlc_asset_url,
        destination: &destination,
        max_bytes: JAR_MAX_BYTES,
        max_time_secs: JAR_MAX_TIME_SECS,
        follow_redirects: true,
        authorization: None,
    })
    .map_err(InstallJarError::Download)?;
    let bytes = std::fs::read(&destination).map_err(|_| InstallJarError::Read);
    let _ = std::fs::remove_file(&destination);
    bytes
}

fn parse_release(text: &str, pin: &ToolchainPin) -> Result<ReleaseAsset, InstallJarError> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|_| InstallJarError::ReleaseMetadata)?;
    let assets = value["assets"]
        .as_array()
        .ok_or(InstallJarError::ReleaseMetadata)?;
    let mut matches = assets.iter().filter(|asset| {
        asset["name"]
            .as_str()
            .is_some_and(|name| name == pin.tlc_asset)
    });
    let asset = matches.next().ok_or(InstallJarError::MissingAsset)?;
    if matches.next().is_some() {
        return Err(InstallJarError::DuplicateAsset);
    }
    let url = asset["browser_download_url"]
        .as_str()
        .ok_or(InstallJarError::ReleaseMetadata)?;
    if url != pin.tlc_asset_url {
        return Err(InstallJarError::AssetUrlMismatch);
    }
    let digest = asset["digest"]
        .as_str()
        .ok_or(InstallJarError::InvalidDigest)?
        .strip_prefix(SHA256_PREFIX)
        .ok_or(InstallJarError::InvalidDigest)?;
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(InstallJarError::InvalidDigest);
    }
    Ok(ReleaseAsset {
        digest: digest.to_string(),
    })
}

fn remove_stale_staging(cache_root: &Path) -> Result<(), InstallJarError> {
    let cutoff = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(STALE_STAGING_SECS))
        .unwrap_or(std::time::UNIX_EPOCH);
    for entry in
        std::fs::read_dir(cache_root).map_err(|_| InstallJarError::Store(JarPinError::Store))?
    {
        let entry = entry.map_err(|_| InstallJarError::Store(JarPinError::Store))?;
        if !entry
            .file_name()
            .to_string_lossy()
            .starts_with(STAGING_PREFIX)
        {
            continue;
        }
        let kind = entry
            .file_type()
            .map_err(|_| InstallJarError::Store(JarPinError::Store))?;
        if !kind.is_file() {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .map_err(|_| InstallJarError::Store(JarPinError::Store))?;
        if modified < cutoff {
            std::fs::remove_file(entry.path())
                .map_err(|_| InstallJarError::Store(JarPinError::Store))?;
        }
    }
    Ok(())
}

fn staging_path(cache_root: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    cache_root.join(format!(
        "{STAGING_PREFIX}.{nanos:x}.{}.{n}.partial",
        std::process::id()
    ))
}

fn is_https_url(value: &str) -> bool {
    value
        .strip_prefix("https://")
        .is_some_and(|rest| !rest.is_empty())
}

fn is_github_api_url(value: &str) -> bool {
    value.strip_prefix("https://api.github.com/").is_some()
}

#[cfg(test)]
mod tests;
