// Copyright (c) Michael Grier.

/// How a requested memory cap was treated.
///
/// `Applied` is only a cap the backend set and read back. A backend with no
/// cap says `Absent`. It does not say `Applied`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapReport {
    NotRequested,
    Applied,
    Absent,
}

/// How a requested CPU pin was treated.
///
/// Windows has more than one pin control, and none is selected. A process
/// group has no pin control. Neither case is `Applied`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinReport {
    NotRequested,
    Applied,
    ControlNotChosen,
    Absent,
}

/// What happens to the tree when the owner handle goes away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KillOnClose {
    Off,
    /// The kernel kills the tree when the last job handle closes, including
    /// when this process crashes.
    Kernel,
    /// Drop kills the tree. A crash does not.
    OnDrop,
}

/// What this containment can actually enforce.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Enforcement {
    pub memory_cap: CapReport,
    pub cpu_pin: PinReport,
    pub kill_on_close: KillOnClose,
}

/// What the caller asked for. A zero memory cap is not a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    pub name: Option<String>,
    pub kill_on_close: bool,
    pub memory_cap_bytes: Option<u64>,
    pub cpu_pin: bool,
}

impl Policy {
    pub fn foreground() -> Self {
        Self {
            name: None,
            kill_on_close: true,
            memory_cap_bytes: None,
            cpu_pin: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContainmentError {
    BadName,
    EmptyMemoryCap,
    CapTooLarge,
    BadPid,
    NameInUse,
    Create,
    Limit,
    BreakawayEnabled,
    Add,
    AlreadyInJob,
    Kill,
}

impl std::fmt::Display for ContainmentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadName => write!(f, "containment name is empty or contains a null"),
            Self::EmptyMemoryCap => write!(f, "memory cap is zero"),
            Self::CapTooLarge => write!(f, "memory cap does not fit the job limit"),
            Self::BadPid => write!(f, "process id is not a process this backend can add"),
            Self::NameInUse => write!(f, "containment name is already a job"),
            Self::Create => write!(f, "containment object could not be created"),
            Self::Limit => write!(f, "containment limit could not be set"),
            Self::BreakawayEnabled => write!(f, "job allows breakaway"),
            Self::Add => write!(f, "process could not be added to the containment"),
            Self::AlreadyInJob => write!(f, "process is already in a job this object cannot nest"),
            Self::Kill => write!(f, "containment tree could not be killed"),
        }
    }
}

impl std::error::Error for ContainmentError {}

/// Report for a process-group backend. It can kill the tree. It has no
/// memory cap and no CPU pin.
pub fn process_group_enforcement(policy: &Policy) -> Enforcement {
    Enforcement {
        memory_cap: match policy.memory_cap_bytes {
            None => CapReport::NotRequested,
            Some(_) => CapReport::Absent,
        },
        cpu_pin: if policy.cpu_pin {
            PinReport::Absent
        } else {
            PinReport::NotRequested
        },
        kill_on_close: if policy.kill_on_close {
            KillOnClose::OnDrop
        } else {
            KillOnClose::Off
        },
    }
}

fn validate(policy: &Policy) -> Result<(), ContainmentError> {
    if let Some(name) = &policy.name
        && (name.is_empty() || name.chars().any(|ch| ch == '\0'))
    {
        return Err(ContainmentError::BadName);
    }
    if policy.memory_cap_bytes == Some(0) {
        return Err(ContainmentError::EmptyMemoryCap);
    }
    Ok(())
}

enum Inner {
    #[cfg(windows)]
    Job(job::Job),
    #[cfg(unix)]
    Group(process_group::ProcessGroup),
}

/// One containment object. Create, add a process, kill the tree.
pub struct Containment {
    inner: Inner,
}

impl Containment {
    pub fn create(policy: Policy) -> Result<Self, ContainmentError> {
        validate(&policy)?;
        #[cfg(windows)]
        {
            Ok(Self {
                inner: Inner::Job(job::Job::create(&policy)?),
            })
        }
        #[cfg(unix)]
        {
            Ok(Self {
                inner: Inner::Group(process_group::ProcessGroup::create(&policy)),
            })
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = policy;
            compile_error!("no containment backend for this target");
        }
    }

    pub fn enforcement(&self) -> Enforcement {
        match &self.inner {
            #[cfg(windows)]
            Inner::Job(job) => job.enforcement(),
            #[cfg(unix)]
            Inner::Group(group) => group.enforcement(),
        }
    }

    /// Place `pid` in this object.
    ///
    /// On a process group the id is the group id after the first add.
    /// Children created later inherit the group only if this add happens
    /// first. Pid 0 is refused: on Unix it means the calling group, and on
    /// Windows it is not a process handle this object may open.
    pub fn add(&mut self, pid: u32) -> Result<(), ContainmentError> {
        if pid == 0 {
            return Err(ContainmentError::BadPid);
        }
        match &mut self.inner {
            #[cfg(windows)]
            Inner::Job(job) => job.add(pid),
            #[cfg(unix)]
            Inner::Group(group) => group.add(pid),
        }
    }

    pub fn kill_tree(&mut self) -> Result<(), ContainmentError> {
        match &mut self.inner {
            #[cfg(windows)]
            Inner::Job(job) => job.kill_tree(),
            #[cfg(unix)]
            Inner::Group(group) => group.kill_tree(),
        }
    }

    /// Arm the process-wide stop handler for this tree.
    ///
    /// One run can be armed. A second call while another run is armed does
    /// not replace it and returns [`None`]. Drop of the returned guard clears
    /// only this run's record. Drop of the containment still kills this tree.
    pub fn arm_foreground_stop(&self) -> Option<ForegroundStop> {
        match &self.inner {
            #[cfg(windows)]
            Inner::Job(job) => job::arm_stop(job.raw_handle()).map(|handle| ForegroundStop {
                #[cfg(windows)]
                handle,
            }),
            #[cfg(unix)]
            Inner::Group(group) => {
                group
                    .pgid()
                    .and_then(process_group::arm_stop)
                    .map(|pgid| ForegroundStop {
                        #[cfg(unix)]
                        pgid,
                    })
            }
        }
    }

    /// Reap direct children of this tree that the waited process did not.
    pub fn reap_tree(&self) {
        #[cfg(unix)]
        if let Inner::Group(group) = &self.inner
            && let Some(pgid) = group.pgid()
        {
            process_group::reap(pgid);
        }
        #[cfg(not(unix))]
        {
            let _ = self;
        }
    }

    #[cfg(all(test, windows))]
    fn job_limit_flags(&self) -> Result<u32, ContainmentError> {
        match &self.inner {
            Inner::Job(job) => job.limit_flags(),
        }
    }

    #[cfg(all(test, windows))]
    fn job_memory_limit(&self) -> Result<usize, ContainmentError> {
        match &self.inner {
            Inner::Job(job) => job.memory_limit(),
        }
    }
}

/// The process-wide stop record for one armed run.
///
/// Drop clears that record only. It does not kill the tree.
pub struct ForegroundStop {
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
    #[cfg(unix)]
    pgid: i32,
}

impl Drop for ForegroundStop {
    fn drop(&mut self) {
        #[cfg(windows)]
        job::disarm_stop(self.handle);
        #[cfg(unix)]
        process_group::disarm_stop(self.pgid);
    }
}

#[cfg(unix)]
pub use process_group::enter_own_process_group;

#[cfg(windows)]
mod job;

#[cfg(unix)]
mod process_group;

#[cfg(test)]
mod tests;
