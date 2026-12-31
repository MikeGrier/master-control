// Copyright (c) Michael Grier.

use std::sync::atomic::{AtomicU64, Ordering};

use super::{
    CapReport, Containment, ContainmentError, Enforcement, KillOnClose, PinReport, Policy,
    process_group_enforcement,
};

const GIB: u64 = 1024 * 1024 * 1024;

fn unique_name(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::AcqRel);
    format!("Local\\master-control-{}-{label}-{n}", std::process::id())
}

fn policy(
    name: Option<String>,
    kill_on_close: bool,
    memory_cap_bytes: Option<u64>,
    cpu_pin: bool,
) -> Policy {
    Policy {
        name,
        kill_on_close,
        memory_cap_bytes,
        cpu_pin,
    }
}

fn refused(policy: Policy) -> ContainmentError {
    match Containment::create(policy) {
        Err(error) => error,
        Ok(_) => panic!("containment was created"),
    }
}

fn expected(policy: &Policy) -> Enforcement {
    #[cfg(windows)]
    {
        Enforcement {
            memory_cap: match policy.memory_cap_bytes {
                None => CapReport::NotRequested,
                Some(_) => CapReport::Applied,
            },
            cpu_pin: if policy.cpu_pin {
                PinReport::ControlNotChosen
            } else {
                PinReport::NotRequested
            },
            kill_on_close: if policy.kill_on_close {
                KillOnClose::Kernel
            } else {
                KillOnClose::Off
            },
        }
    }
    #[cfg(unix)]
    {
        process_group_enforcement(policy)
    }
}

#[test]
fn ten_policies_create() {
    let cases = [
        policy(None, false, None, false),
        policy(None, true, None, false),
        policy(None, false, Some(GIB), false),
        policy(None, true, Some(GIB), false),
        policy(None, false, None, true),
        policy(None, true, Some(2 * GIB), true),
        policy(Some(unique_name("named")), false, None, false),
        policy(Some(unique_name("named-kill")), true, None, false),
        policy(Some(unique_name("named-cap")), false, Some(GIB), false),
        policy(Some(unique_name("named-pin")), true, Some(GIB), true),
    ];
    for case in cases {
        let created = Containment::create(case.clone()).unwrap();
        assert_eq!(created.enforcement(), expected(&case));
    }
}

#[test]
fn foreground_asks_for_kill_on_close_and_nothing_else() {
    let policy = Policy::foreground();
    assert!(policy.kill_on_close);
    assert!(policy.name.is_none());
    assert!(policy.memory_cap_bytes.is_none());
    assert!(!policy.cpu_pin);
    let created = Containment::create(policy).unwrap();
    assert_eq!(
        created.enforcement().kill_on_close,
        expected(&Policy::foreground()).kill_on_close
    );
}

#[test]
fn empty_name_is_refused() {
    assert_eq!(
        refused(policy(Some(String::new()), false, None, false)),
        ContainmentError::BadName
    );
}

#[test]
fn embedded_nul_is_refused() {
    assert_eq!(
        refused(policy(Some("job\0name".to_string()), false, None, false)),
        ContainmentError::BadName
    );
}

#[test]
fn zero_memory_cap_is_refused() {
    assert_eq!(
        refused(policy(None, false, Some(0), false)),
        ContainmentError::EmptyMemoryCap
    );
}

#[test]
fn pid_zero_is_refused() {
    let mut created = Containment::create(policy(None, false, None, false)).unwrap();
    match created.add(0) {
        Err(error) => assert_eq!(error, ContainmentError::BadPid),
        Ok(()) => panic!("pid 0 was added"),
    }
}

#[cfg(windows)]
#[test]
fn a_taken_name_is_not_a_second_object() {
    let name = unique_name("collision");
    let held = Containment::create(policy(Some(name.clone()), false, None, false)).unwrap();
    match Containment::create(policy(Some(name), false, None, false)) {
        Err(error) => assert_eq!(error, ContainmentError::NameInUse),
        Ok(_) => panic!("a taken name created a second job"),
    }
    drop(held);
}

#[cfg(unix)]
#[test]
fn a_name_is_not_a_kernel_object() {
    let name = unique_name("same");
    let first = Containment::create(policy(Some(name.clone()), false, None, false)).unwrap();
    let second = Containment::create(policy(Some(name), false, None, false)).unwrap();
    drop((first, second));
}

#[test]
fn cpu_pin_is_not_applied() {
    let created = Containment::create(policy(None, false, None, true)).unwrap();
    assert_ne!(created.enforcement().cpu_pin, PinReport::Applied);
    #[cfg(windows)]
    assert_eq!(created.enforcement().cpu_pin, PinReport::ControlNotChosen);
    #[cfg(unix)]
    assert_eq!(created.enforcement().cpu_pin, PinReport::Absent);
}

#[test]
fn a_process_group_reports_a_missing_cap_and_pin() {
    let report = process_group_enforcement(&policy(None, true, Some(GIB), true));
    assert_eq!(report.memory_cap, CapReport::Absent);
    assert_eq!(report.cpu_pin, PinReport::Absent);
    assert_eq!(report.kill_on_close, KillOnClose::OnDrop);
}

#[cfg(unix)]
#[test]
fn a_reservation_installs_our_handler_and_drop_restores_the_previous_one() {
    let _slot = super::stop_slot_test_lock();
    let before_int = current_action(libc::SIGINT);
    let before_term = current_action(libc::SIGTERM);
    let held = super::process_group::reserve_stop().expect("reserve");
    let installed = current_action(libc::SIGINT);
    assert_ne!(installed.sa_sigaction, before_int.sa_sigaction);
    assert!(super::process_group::reserve_stop().is_none());
    drop(held);
    let after_int = current_action(libc::SIGINT);
    let after_term = current_action(libc::SIGTERM);
    assert_eq!(after_int.sa_sigaction, before_int.sa_sigaction);
    assert_eq!(after_int.sa_flags, before_int.sa_flags);
    assert_eq!(after_term.sa_sigaction, before_term.sa_sigaction);
}

#[cfg(unix)]
#[test]
fn a_stop_while_reserved_keeps_our_handler_and_claims_the_stop() {
    let _slot = super::stop_slot_test_lock();
    let before = current_action(libc::SIGINT);
    let held = super::process_group::reserve_stop().expect("reserve");
    let installed = current_action(libc::SIGINT);
    super::process_group::stop_handler(libc::SIGINT);
    let during = current_action(libc::SIGINT);
    assert_eq!(during.sa_sigaction, installed.sa_sigaction);
    assert!(super::stop_phase::stop_requested());
    drop(held);
    let after = current_action(libc::SIGINT);
    assert_eq!(after.sa_sigaction, before.sa_sigaction);
    assert!(!super::stop_phase::stop_requested());
}

#[cfg(unix)]
fn current_action(signal: i32) -> libc::sigaction {
    unsafe {
        let mut action = std::mem::zeroed();
        assert_eq!(libc::sigaction(signal, std::ptr::null(), &mut action), 0);
        action
    }
}

#[test]
fn killing_an_empty_tree_succeeds_twice() {
    let mut created = Containment::create(policy(None, false, None, false)).unwrap();
    created.kill_tree().unwrap();
    created.kill_tree().unwrap();
}

#[cfg(windows)]
#[test]
fn the_stop_slot_shares_the_job_and_a_clone_outlives_disarm() {
    let _slot = super::stop_slot_test_lock();
    let job = super::job::Job::create(&policy(None, false, None, false)).unwrap();
    let other = super::job::Job::create(&policy(None, false, None, false)).unwrap();
    let first = super::job::arm_stop(&job).expect("arm");
    assert!(super::job::arm_stop(&job).is_none());
    let kept = first.clone();
    super::job::disarm_stop(&super::job::StopToken::from_job(&other));
    assert!(
        super::job::arm_stop(&job).is_none(),
        "a different job cleared the armed one"
    );
    super::job::disarm_stop(&first);
    drop(first);
    assert!(kept.still_open());
    let second = super::job::arm_stop(&job).expect("rearm");
    super::job::disarm_stop(&second);
    assert!(kept.still_open());
}

#[cfg(windows)]
#[test]
fn breakaway_bits_stay_clear_and_a_cap_is_the_cap_read_back() {
    use windows_sys::Win32::System::JobObjects::{
        JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_JOB_MEMORY,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
    };

    let created = Containment::create(policy(None, true, Some(GIB), false)).unwrap();
    let flags = created.job_limit_flags().unwrap();
    let breakaway = JOB_OBJECT_LIMIT_BREAKAWAY_OK | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
    assert_eq!(flags & breakaway, 0);
    assert_ne!(flags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, 0);
    assert_ne!(flags & JOB_OBJECT_LIMIT_JOB_MEMORY, 0);
    assert_eq!(created.job_memory_limit().unwrap() as u64, GIB);

    let plain = Containment::create(policy(None, false, None, false)).unwrap();
    let plain_flags = plain.job_limit_flags().unwrap();
    assert_eq!(plain_flags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, 0);
    assert_eq!(plain_flags & JOB_OBJECT_LIMIT_JOB_MEMORY, 0);
}

#[test]
fn add_then_kill_or_report_already_in_job() {
    let mut child = spawn_sleeper();
    let pid = child.id();
    let mut created = Containment::create(Policy::foreground()).unwrap();
    match created.add(pid) {
        Ok(()) => {
            created.kill_tree().unwrap();
            let status = child.wait().expect("child wait");
            assert!(!status.success(), "tree kill left the child running");
        }
        Err(ContainmentError::AlreadyInJob) => {
            let _ = child.kill();
            let _ = child.wait();
        }
        Err(other) => panic!("add failed for a reason other than an existing job: {other}"),
    }
}

fn spawn_sleeper() -> std::process::Child {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_BREAKAWAY_FROM_JOB;

        let mut command = std::process::Command::new("ping");
        command.args(["-n", "8", "127.0.0.1"]);
        command.creation_flags(CREATE_BREAKAWAY_FROM_JOB);
        if let Ok(child) = command.spawn() {
            return child;
        }
        std::process::Command::new("ping")
            .args(["-n", "8", "127.0.0.1"])
            .spawn()
            .expect("ping")
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let mut command = std::process::Command::new("sleep");
        command.arg("30");
        // The child is in its own group before exec. A parent setpgid after
        // that exec fails; getpgid still reports this group.
        unsafe {
            command.pre_exec(|| super::enter_own_process_group());
        }
        command.spawn().expect("sleep")
    }
}

#[cfg(unix)]
#[test]
fn a_stale_reservation_word_does_not_claim_the_next_run() {
    let _slot = super::stop_slot_test_lock();
    let held = super::process_group::reserve_stop().expect("reserve");
    let stale = super::process_group::armed_word();
    drop(held);
    let held = super::process_group::reserve_stop().expect("reserve again");
    super::process_group::apply_observed(stale);
    assert!(!super::stop_phase::stop_requested());
    drop(held);
}

#[cfg(unix)]
#[test]
fn a_stop_claimed_while_reserved_kills_the_published_group() {
    let _slot = super::stop_slot_test_lock();
    let mut command = std::process::Command::new("sleep");
    command.arg("2");
    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(|| super::enter_own_process_group());
    }
    let mut child = command.spawn().expect("sleep");
    let held = super::process_group::reserve_stop().expect("reserve");
    super::process_group::stop_handler(libc::SIGINT);
    let pgid = i32::try_from(child.id()).expect("pid fits");
    super::process_group::publish_stop(pgid);
    let status = child.wait().expect("child wait");
    assert!(!status.success(), "published group was not killed");
    drop(held);
}

#[cfg(windows)]
#[test]
fn a_claimed_stop_before_resume_does_not_start_the_process() {
    let _slot = super::stop_slot_test_lock();
    let mut created = Containment::create(Policy::foreground()).unwrap();
    let stop = created.reserve_foreground_stop().expect("reserve");
    assert_eq!(super::job::deliver_console_stop(), 1);
    assert!(stop.stop_requested());
    let mut child = spawn_suspended_sleeper();
    match created.add(child.id()) {
        Ok(()) => {
            assert!(!super::resume_member_unless_stopped(
                &mut created,
                child.id()
            ));
            let status = child.wait().expect("child wait");
            assert!(!status.success(), "suspended process was not killed");
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    drop(stop);
}

#[cfg(windows)]
#[test]
fn resume_starts_the_process_when_no_stop_is_claimed() {
    let _slot = super::stop_slot_test_lock();
    let mut created = Containment::create(Policy::foreground()).unwrap();
    let stop = created.reserve_foreground_stop().expect("reserve");
    let mut child = spawn_suspended_sleeper();
    match created.add(child.id()) {
        Ok(()) => {
            assert!(super::resume_member_unless_stopped(
                &mut created,
                child.id()
            ));
            std::thread::sleep(std::time::Duration::from_millis(100));
            assert!(child.try_wait().expect("try_wait").is_none());
            created.kill_tree().unwrap();
            let status = child.wait().expect("child wait");
            assert!(!status.success());
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    drop(stop);
}

#[cfg(windows)]
fn spawn_suspended_sleeper() -> std::process::Child {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_SUSPENDED};

    let mut command = std::process::Command::new("ping");
    command.args(["-n", "8", "127.0.0.1"]);
    command.creation_flags(CREATE_SUSPENDED | CREATE_BREAKAWAY_FROM_JOB);
    if let Ok(child) = command.spawn() {
        return child;
    }
    std::process::Command::new("ping")
        .args(["-n", "8", "127.0.0.1"])
        .creation_flags(CREATE_SUSPENDED)
        .spawn()
        .expect("ping")
}
