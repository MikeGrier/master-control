// Copyright (c) Michael Grier.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

mod execute;

pub use execute::{ProcessEnd, Request, StartError, execute};

/// Flag spellings the launcher owns. Changing one is a breaking change for
/// every run that records the command line.
pub mod flags {
    pub const ACTIVE_PROCESSOR_COUNT: &str = "-XX:ActiveProcessorCount=";
    pub const HEAP: &str = "-Xmx";
    pub const THREAD_STACK: &str = "-Xss1g";
    pub const PARALLEL_GC: &str = "-XX:+UseParallelGC";
    pub const WORKERS: &str = "-workers";
    pub const NO_GENERATE_SPEC_TE: &str = "-noGenerateSpecTE";
    pub const METADIR: &str = "-metadir";
    pub const JAR: &str = "-jar";
    pub const HEAP_UNIT: &str = "g";
}

/// Why a request cannot become a command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchError {
    /// A slot width of zero is not a request.
    NoWorkers,
    /// A heap of zero is not a request.
    NoHeap,
    /// TLC state has nowhere to go.
    NoMetadir,
    /// Java receives the path as a Unicode argument. A path that is not
    /// Unicode would be a different directory from the one created.
    PathNotUnicode,
}

impl std::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoWorkers => write!(f, "slot width is zero"),
            Self::NoHeap => write!(f, "requested heap is zero"),
            Self::NoMetadir => write!(f, "metadir is empty"),
            Self::PathNotUnicode => write!(f, "path is not Unicode"),
        }
    }
}

impl std::error::Error for LaunchError {}

/// Requested Java heap, in gibibytes. The launcher writes `-Xmx` from this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeapGib(u32);

impl HeapGib {
    pub fn new(gibibytes: u32) -> Result<Self, LaunchError> {
        if gibibytes == 0 {
            return Err(LaunchError::NoHeap);
        }
        Ok(Self(gibibytes))
    }

    pub fn gibibytes(self) -> u32 {
        self.0
    }
}

/// CPUs plus heap, assigned before the OS is asked.
///
/// Java is told this width with `-XX:ActiveProcessorCount` and `-workers`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    width: u32,
    heap: HeapGib,
}

impl Slot {
    pub fn new(width: u32, heap: HeapGib) -> Result<Self, LaunchError> {
        if width == 0 {
            return Err(LaunchError::NoWorkers);
        }
        Ok(Self { width, heap })
    }

    pub fn width(self) -> u32 {
        self.width
    }

    pub fn heap(self) -> HeapGib {
        self.heap
    }
}

/// One slot, the whole request. There is no schedule and no second slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForegroundRun {
    slot: Slot,
    metadir: PathBuf,
}

impl ForegroundRun {
    pub fn new(slot: Slot, metadir: impl Into<PathBuf>) -> Result<Self, LaunchError> {
        let metadir = metadir.into();
        if metadir.as_os_str().is_empty() {
            return Err(LaunchError::NoMetadir);
        }
        if metadir.to_str().is_none() {
            return Err(LaunchError::PathNotUnicode);
        }
        Ok(Self { slot, metadir })
    }

    pub fn slot(&self) -> Slot {
        self.slot
    }

    pub fn metadir(&self) -> &Path {
        &self.metadir
    }

    /// The one argument list for this run.
    pub fn arguments(&self) -> ArgumentList {
        ArgumentList::from_slot(self.slot, &self.metadir)
    }
}

/// JVM flags, then TLC flags.
///
/// The launcher places `-jar` and the pinned jar between the two groups.
/// The concatenated list is not an argv: JVM flags handed to TLC are not
/// this command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArgumentList {
    jvm: Vec<String>,
    tlc: Vec<String>,
}

impl ArgumentList {
    fn from_slot(slot: Slot, metadir: &Path) -> Self {
        let width = slot.width.to_string();
        let heap = format!(
            "{}{}{}",
            flags::HEAP,
            slot.heap.gibibytes(),
            flags::HEAP_UNIT
        );
        let jvm = vec![
            format!("{}{width}", flags::ACTIVE_PROCESSOR_COUNT),
            heap,
            flags::THREAD_STACK.to_string(),
            flags::PARALLEL_GC.to_string(),
        ];
        let tlc = vec![
            flags::WORKERS.to_string(),
            width,
            flags::NO_GENERATE_SPEC_TE.to_string(),
            flags::METADIR.to_string(),
            // `ForegroundRun::new` refuses a metadir that is not Unicode, and
            // this list is built from that run. The argument is the path that
            // was created, not a replacement of its non-Unicode bytes.
            metadir.to_str().expect("metadir is Unicode").to_string(),
        ];
        Self { jvm, tlc }
    }

    pub fn jvm(&self) -> &[String] {
        &self.jvm
    }

    pub fn tlc(&self) -> &[String] {
        &self.tlc
    }

    /// JVM flags followed by TLC flags. One list, two groups.
    pub fn flags(&self) -> Vec<String> {
        self.jvm.iter().chain(self.tlc.iter()).cloned().collect()
    }
}

/// JVM flags, then `-jar` and the pinned jar, then TLC flags, then `tlc_args`.
///
/// `tlc_args` is where the caller puts the spec. The owned flags do not
/// include it. A relative jar is still one argument; [`execute`] refuses to
/// start one.
pub fn command_line<S: AsRef<OsStr>>(
    jar: &Path,
    arguments: &ArgumentList,
    tlc_args: &[S],
) -> Vec<OsString> {
    let mut line =
        Vec::with_capacity(arguments.jvm().len() + arguments.tlc().len() + tlc_args.len() + 2);
    line.extend(arguments.jvm().iter().map(OsString::from));
    line.push(OsString::from(flags::JAR));
    line.push(jar.as_os_str().to_os_string());
    line.extend(arguments.tlc().iter().map(OsString::from));
    line.extend(tlc_args.iter().map(|arg| arg.as_ref().to_os_string()));
    line
}

#[cfg(test)]
mod tests;
