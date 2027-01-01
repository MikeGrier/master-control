// Copyright (c) Michael Grier.

use std::ffi::OsString;
use std::path::Path;

use crate::install::{InstallJarError, InstalledJar, install_jar};
use crate::outcome;
use crate::tlc::{self, CommandRequest};
use crate::toolchain;

const TOOLCHAIN_VERB: &str = "toolchain";
const INSTALL_ACTION: &str = "install";
const INSTALL_COULD_NOT_RUN: i32 = 1;

#[derive(Debug, PartialEq, Eq)]
pub struct CliOutcome {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl CliOutcome {
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            exit_code: outcome::exits::USAGE,
            stdout: outcome::Outcome::Usage.to_string(),
            stderr: message.into(),
        }
    }

    fn failed(message: impl Into<String>) -> Self {
        Self {
            exit_code: INSTALL_COULD_NOT_RUN,
            stdout: "could-not-install".to_string(),
            stderr: message.into(),
        }
    }

    fn installed(pin: &toolchain::ToolchainPin, jar: &InstalledJar) -> Self {
        let action = if jar.downloaded {
            "downloaded"
        } else {
            "already present"
        };
        Self {
            exit_code: 0,
            stdout: format!(
                "TLC {} {} {} ({})",
                pin.tlc_version, pin.tlc_asset, jar.digest, action
            ),
            stderr: String::new(),
        }
    }
}

pub struct DispatchRequest<'a> {
    pub pin_text: &'a str,
    pub java_home: Option<&'a Path>,
    pub cache_root: &'a Path,
    pub args: &'a [OsString],
    pub env: &'a [(OsString, OsString)],
    pub github_token: Option<&'a str>,
}

type JarInstaller<'a> = dyn Fn(&toolchain::ToolchainPin, &Path, Option<&str>) -> Result<InstalledJar, InstallJarError>
    + 'a;

/// Dispatch the top-level verb. `tlc run` keeps its existing outcome.
pub fn dispatch(request: &DispatchRequest<'_>) -> CliOutcome {
    dispatch_with(request, &install_jar)
}

fn dispatch_with(request: &DispatchRequest<'_>, install: &JarInstaller<'_>) -> CliOutcome {
    match request.args.first().and_then(|arg| arg.to_str()) {
        Some("tlc") => from_tlc(tlc::run_command(
            &CommandRequest {
                pin_text: request.pin_text,
                java_home: request.java_home,
                cache_root: request.cache_root,
                args: request.args,
                env: request.env,
            },
            std::io::sink(),
            std::io::sink(),
        )),
        Some(TOOLCHAIN_VERB) => dispatch_toolchain(request, install),
        Some(other) => CliOutcome::usage(format!("unknown verb {other}")),
        None => CliOutcome::usage("usage: master-control <tlc|toolchain> ..."),
    }
}

fn dispatch_toolchain(request: &DispatchRequest<'_>, install: &JarInstaller<'_>) -> CliOutcome {
    if request.args.len() != 2 || request.args[1].to_str() != Some(INSTALL_ACTION) {
        return CliOutcome::usage("usage: master-control toolchain install");
    }
    let pin = match toolchain::parse_pin(request.pin_text) {
        Ok(pin) => pin,
        Err(error) => return CliOutcome::usage(error.to_string()),
    };
    match install(&pin, request.cache_root, request.github_token) {
        Ok(jar) => CliOutcome::installed(&pin, &jar),
        Err(error @ (InstallJarError::InvalidPin | InstallJarError::InvalidCacheRoot)) => {
            CliOutcome::usage(error.to_string())
        }
        Err(error) => CliOutcome::failed(error.to_string()),
    }
}

fn from_tlc(outcome: tlc::CommandOutcome) -> CliOutcome {
    CliOutcome {
        exit_code: outcome.exit_code,
        stdout: outcome.outcome.to_string(),
        stderr: outcome.message,
    }
}

#[cfg(test)]
mod tests;
