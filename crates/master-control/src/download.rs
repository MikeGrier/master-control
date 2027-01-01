// Copyright (c) Michael Grier.

use std::fs::OpenOptions;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use sha2::{Digest, Sha256};

const CONNECT_TIMEOUT_SECS: u64 = 30;
const STALL_SPEED_BYTES_PER_SEC: u64 = 1;
const STALL_TIME_SECS: u64 = 30;
const MAX_REDIRECTS: u64 = 5;
const HASH_BUFFER_BYTES: usize = 64 * 1024;

/// The request boundary for one download.
///
/// The caller owns the destination name and its lifetime. A destination that
/// already exists is never replaced. `max_time_secs` bounds the whole request,
/// while the fixed connect and per-read stall limits bound an unresponsive
/// connection.
pub struct DownloadRequest<'a> {
    pub curl: &'a Path,
    pub url: &'a str,
    pub destination: &'a Path,
    pub max_bytes: u64,
    pub max_time_secs: u64,
    pub follow_redirects: bool,
    pub authorization: Option<&'a str>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Downloaded {
    pub path: PathBuf,
    pub sha256: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DownloadError {
    InvalidUrl,
    InvalidAuthorization,
    InvalidLimit,
    DestinationExists,
    CreateDestination,
    Start,
    WriteAuthorization,
    Failed,
    Read,
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidUrl => write!(f, "download URL is not https"),
            Self::InvalidAuthorization => write!(f, "download authorization is invalid"),
            Self::InvalidLimit => write!(f, "download limit is invalid"),
            Self::DestinationExists => write!(f, "download destination already exists"),
            Self::CreateDestination => write!(f, "download destination could not be created"),
            Self::Start => write!(f, "curl could not be started"),
            Self::WriteAuthorization => write!(f, "curl configuration could not be written"),
            Self::Failed => write!(f, "curl download failed"),
            Self::Read => write!(f, "downloaded file could not be read"),
        }
    }
}

impl std::error::Error for DownloadError {}

/// Return `curl.exe` from the Windows system directory, or `curl` from `PATH`.
///
pub fn system_curl() -> PathBuf {
    #[cfg(windows)]
    {
        std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .map(|root| root.join("System32").join("curl.exe"))
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\curl.exe"))
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("curl")
    }
}

/// Run `curl` to `request.destination` and hash the bytes it wrote.
///
/// Any failure removes the reserved destination. An authorization value is
/// written to `curl`'s configuration stream, never placed in its arguments.
pub fn fetch(request: &DownloadRequest<'_>) -> Result<Downloaded, DownloadError> {
    validate(request)?;
    reserve(request.destination)?;
    let result = fetch_reserved(request);
    if result.is_err() {
        let _ = std::fs::remove_file(request.destination);
    }
    result
}

fn validate(request: &DownloadRequest<'_>) -> Result<(), DownloadError> {
    if !request.url.starts_with("https://") || request.url.len() == "https://".len() {
        return Err(DownloadError::InvalidUrl);
    }
    if request.max_bytes == 0 || request.max_time_secs == 0 {
        return Err(DownloadError::InvalidLimit);
    }
    if request
        .authorization
        .is_some_and(|value| value.is_empty() || value.contains('\r') || value.contains('\n'))
    {
        return Err(DownloadError::InvalidAuthorization);
    }
    Ok(())
}

fn reserve(path: &Path) -> Result<(), DownloadError> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map(|_| ())
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                DownloadError::DestinationExists
            } else {
                DownloadError::CreateDestination
            }
        })
}

fn fetch_reserved(request: &DownloadRequest<'_>) -> Result<Downloaded, DownloadError> {
    let max_bytes = request.max_bytes.to_string();
    let max_time = request.max_time_secs.to_string();
    let mut command = Command::new(request.curl);
    command
        .arg("-q")
        .arg("--fail")
        .arg("--proto")
        .arg("=https")
        .arg("--proto-redir")
        .arg("=https")
        .arg("--connect-timeout")
        .arg(CONNECT_TIMEOUT_SECS.to_string())
        .arg("--speed-limit")
        .arg(STALL_SPEED_BYTES_PER_SEC.to_string())
        .arg("--speed-time")
        .arg(STALL_TIME_SECS.to_string())
        .arg("--max-time")
        .arg(max_time)
        .arg("--max-filesize")
        .arg(max_bytes)
        .arg("--remove-on-error")
        .arg("--output")
        .arg(request.destination)
        .arg(request.url);
    if request.follow_redirects {
        command
            .arg("--location")
            .arg("--max-redirs")
            .arg(MAX_REDIRECTS.to_string());
    }
    if request.authorization.is_some() {
        command.arg("--config").arg("-");
    }
    let mut child = command
        .stdin(if request.authorization.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| DownloadError::Start)?;
    if let Some(authorization) = request.authorization {
        let config = format!(
            "header = \"Authorization: Bearer {}\"\n",
            escape(authorization)
        );
        let written = child
            .stdin
            .take()
            .ok_or(DownloadError::WriteAuthorization)
            .and_then(|mut stdin| {
                stdin
                    .write_all(config.as_bytes())
                    .map_err(|_| DownloadError::WriteAuthorization)
            });
        if let Err(error) = written {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|_| DownloadError::Failed)?;
    if !output.status.success() {
        return Err(DownloadError::Failed);
    }
    let sha256 = hash_file(request.destination)?;
    Ok(Downloaded {
        path: request.destination.to_path_buf(),
        sha256,
    })
}

fn escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn hash_file(path: &Path) -> Result<String, DownloadError> {
    let file = std::fs::File::open(path).map_err(|_| DownloadError::Read)?;
    let mut reader = BufReader::new(file);
    let mut hash = Sha256::new();
    let mut bytes = [0; HASH_BUFFER_BYTES];
    loop {
        let read = reader.read(&mut bytes).map_err(|_| DownloadError::Read)?;
        if read == 0 {
            break;
        }
        hash.update(&bytes[..read]);
    }
    Ok(crate::toolchain::encode_hex(hash.finalize().as_slice()))
}

#[cfg(test)]
mod tests;
