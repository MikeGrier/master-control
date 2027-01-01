// Copyright (c) Michael Grier.

use std::ffi::OsString;
use std::path::Path;

use super::execute::{ProcessEnd, Request, StartError, execute, process_end};
use super::{ArgumentList, ForegroundRun, HeapGib, LaunchError, Slot, command_line, flags};

fn run(width: u32, heap: u32, metadir: &str) -> ArgumentList {
    let slot = Slot::new(width, HeapGib::new(heap).unwrap()).unwrap();
    ForegroundRun::new(slot, metadir).unwrap().arguments()
}

fn expect(width: u32, heap: u32, metadir: &str) -> Vec<String> {
    vec![
        format!("{}{width}", flags::ACTIVE_PROCESSOR_COUNT),
        format!("{}{heap}{}", flags::HEAP, flags::HEAP_UNIT),
        flags::THREAD_STACK.to_string(),
        flags::PARALLEL_GC.to_string(),
        flags::WORKERS.to_string(),
        width.to_string(),
        flags::NO_GENERATE_SPEC_TE.to_string(),
        flags::METADIR.to_string(),
        metadir.to_string(),
    ]
}

#[cfg(unix)]
#[test]
fn a_non_unicode_metadir_is_refused() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let slot = Slot::new(1, HeapGib::new(1).unwrap()).unwrap();
    let path = Path::new(OsStr::from_bytes(b"/tmp/mc-\xff-meta"));
    let err = ForegroundRun::new(slot, path).expect_err("non-unicode");
    assert_eq!(err, LaunchError::PathNotUnicode);
}

#[test]
fn flag_spellings_are_the_command_the_inventory_uses() {
    assert_eq!(flags::ACTIVE_PROCESSOR_COUNT, "-XX:ActiveProcessorCount=");
    assert_eq!(flags::HEAP, "-Xmx");
    assert_eq!(flags::THREAD_STACK, "-Xss1g");
    assert_eq!(flags::PARALLEL_GC, "-XX:+UseParallelGC");
    assert_eq!(flags::WORKERS, "-workers");
    assert_eq!(flags::NO_GENERATE_SPEC_TE, "-noGenerateSpecTE");
    assert_eq!(flags::METADIR, "-metadir");
    assert_eq!(flags::HEAP_UNIT, "g");
}

#[test]
fn ten_requests_produce_one_list_each() {
    let cases = [
        (1, 1, ".scratch/tlc/states/a"),
        (2, 2, ".scratch/tlc/states/b"),
        (3, 4, ".scratch/tlc/states/c"),
        (4, 8, ".scratch/tlc/states/d"),
        (6, 12, ".scratch/tlc/states/e"),
        (8, 16, ".scratch/tlc/states/f"),
        (12, 24, ".scratch/tlc/states/g"),
        (16, 32, ".scratch/tlc/states/h"),
        (24, 48, ".scratch/tlc/states/i"),
        (32, 64, ".scratch/tlc/states/j"),
    ];
    for (width, heap, metadir) in cases {
        let list = run(width, heap, metadir);
        assert_eq!(list.flags(), expect(width, heap, metadir));
        assert_eq!(list.jvm().len(), 4);
        assert_eq!(list.tlc().len(), 5);
    }
}

#[test]
fn the_two_tlc_flags_are_always_present() {
    let cases = [
        (1, 1, "states/one"),
        (5, 7, "states/five"),
        (9, 3, "states/nine"),
        (15, 20, "states/fifteen"),
    ];
    for (width, heap, metadir) in cases {
        let flags = run(width, heap, metadir).flags();
        assert!(flags.iter().any(|flag| flag == "-noGenerateSpecTE"));
        let metadir_at = flags.iter().position(|flag| flag == "-metadir");
        assert_eq!(
            metadir_at.map(|index| flags[index + 1].as_str()),
            Some(metadir)
        );
    }
}

#[test]
fn processor_count_and_workers_are_the_slot_width() {
    let list = run(7, 11, "states/width");
    assert_eq!(list.jvm()[0], "-XX:ActiveProcessorCount=7");
    assert_eq!(&list.tlc()[0..2], ["-workers", "7"]);
}

#[test]
fn heap_is_written_as_xmx() {
    let list = run(1, 9, "states/heap");
    assert_eq!(list.jvm()[1], "-Xmx9g");
}

#[test]
fn a_foreground_run_is_one_slot() {
    let slot = Slot::new(4, HeapGib::new(8).unwrap()).unwrap();
    let run = ForegroundRun::new(slot, "states/whole").unwrap();
    assert_eq!(run.slot().width(), 4);
    assert_eq!(run.slot().heap().gibibytes(), 8);
    let workers = run
        .arguments()
        .flags()
        .into_iter()
        .filter(|flag| flag == "-workers")
        .count();
    assert_eq!(workers, 1);
}

#[test]
fn jvm_flags_stay_out_of_the_tlc_group() {
    let list = run(2, 4, "states/split");
    assert!(list.tlc().iter().all(|flag| !flag.starts_with("-X")));
    assert!(list.tlc().iter().all(|flag| !flag.starts_with("-XX:")));
    assert!(list.jvm().iter().all(|flag| flag != "-workers"));
    assert!(list.jvm().iter().all(|flag| flag != "-metadir"));
}

#[test]
fn a_metadir_with_spaces_is_one_argument() {
    let metadir = "states/my config";
    let list = run(1, 1, metadir);
    assert_eq!(list.tlc().last().map(String::as_str), Some(metadir));
    assert!(!list.flags().iter().any(|flag| flag == "my"));
}

#[test]
fn a_relative_metadir_is_kept() {
    let list = run(1, 2, "states/cfg");
    assert_eq!(list.tlc().last().map(String::as_str), Some("states/cfg"));
    assert!(Path::new("states/cfg").is_relative());
}

#[test]
fn zero_width_is_not_a_slot() {
    let heap = HeapGib::new(1).unwrap();
    assert_eq!(Slot::new(0, heap), Err(LaunchError::NoWorkers));
}

#[test]
fn zero_heap_is_not_a_request() {
    assert_eq!(HeapGib::new(0), Err(LaunchError::NoHeap));
}

#[test]
fn an_empty_metadir_is_refused() {
    let slot = Slot::new(1, HeapGib::new(1).unwrap()).unwrap();
    assert_eq!(ForegroundRun::new(slot, ""), Err(LaunchError::NoMetadir));
}

#[test]
fn the_extreme_width_and_heap_are_still_one_list() {
    let list = run(u32::MAX, u32::MAX, "states/extreme");
    assert_eq!(
        list.jvm()[0],
        format!("-XX:ActiveProcessorCount={}", u32::MAX)
    );
    assert_eq!(list.jvm()[1], format!("-Xmx{}g", u32::MAX));
    assert_eq!(list.tlc()[1], u32::MAX.to_string());
    assert!(list.flags().iter().any(|flag| flag == "-noGenerateSpecTE"));
}

fn stored(width: u32, heap: u32, metadir: &str) -> ForegroundRun {
    let slot = Slot::new(width, HeapGib::new(heap).unwrap()).unwrap();
    ForegroundRun::new(slot, metadir).unwrap()
}

#[test]
fn command_line_puts_the_jar_between_the_groups() {
    let cases = [
        (1, 1, "states/a", "spec.tla"),
        (2, 2, "states/b", "Queue.tla"),
        (3, 4, "states/c", "Witness.tla"),
        (4, 8, "states/d", "other.tla"),
        (6, 12, "states/e", "cfg.tla"),
        (8, 16, "states/my config", "spec.tla"),
        (12, 24, "states/g", "A.tla"),
        (16, 32, "states/h", "B.tla"),
        (24, 48, "states/i", "C.tla"),
        (32, 64, "states/j", "D.tla"),
    ];
    let jar = std::env::temp_dir().join("tla2tools.jar");
    for (width, heap, metadir, spec) in cases {
        let run = stored(width, heap, metadir);
        let line = command_line(&jar, &run.arguments(), &[spec, "-config", "spec.cfg"]);
        let jar_flag = line.iter().position(|arg| arg == flags::JAR).expect("-jar");
        assert_eq!(line[jar_flag - 1], flags::PARALLEL_GC);
        assert_eq!(line[jar_flag + 1], jar.as_os_str());
        assert_eq!(line[jar_flag + 2], flags::WORKERS);
        assert_eq!(line[jar_flag + 3], OsString::from(width.to_string()));
        assert!(line.iter().any(|arg| arg == metadir));
        assert_eq!(line[line.len() - 3], OsString::from(spec));
        assert_eq!(line[line.len() - 2], OsString::from("-config"));
        assert_eq!(line[line.len() - 1], OsString::from("spec.cfg"));
        assert!(!line.iter().any(|arg| arg == "my"));
    }
}

#[test]
fn a_relative_java_is_not_an_exit() {
    let run = stored(1, 1, "states/rel");
    let jar = std::env::temp_dir().join("tla2tools.jar");
    let log = std::env::temp_dir().join("mc-launch-rel-java.out");
    let request = Request {
        java: Path::new("java"),
        jar: &jar,
        run: &run,
        working_dir: &std::env::temp_dir(),
        log: &log,
        tlc_args: &[],
        env: &[],
    };
    assert_eq!(
        execute(&request, std::io::sink(), std::io::sink()),
        Err(StartError::JavaNotAbsolute)
    );
}

#[test]
fn a_relative_jar_is_not_an_exit() {
    let run = stored(1, 1, "states/rel");
    let java = std::env::current_exe().expect("test exe");
    let log = std::env::temp_dir().join("mc-launch-rel-jar.out");
    let request = Request {
        java: &java,
        jar: Path::new("tla2tools.jar"),
        run: &run,
        working_dir: &std::env::temp_dir(),
        log: &log,
        tlc_args: &[],
        env: &[],
    };
    assert_eq!(
        execute(&request, std::io::sink(), std::io::sink()),
        Err(StartError::JarNotAbsolute)
    );
}

#[test]
fn a_missing_program_is_not_exit_zero() {
    let run = stored(1, 1, "states/missing");
    let java = std::env::temp_dir().join(format!("missing-java-{}", std::process::id()));
    let jar = std::env::temp_dir().join("tla2tools.jar");
    let log = std::env::temp_dir().join(format!("mc-launch-missing-{}.out", std::process::id()));
    let request = Request {
        java: &java,
        jar: &jar,
        run: &run,
        working_dir: &std::env::temp_dir(),
        log: &log,
        tlc_args: &[],
        env: &[],
    };
    let error = execute(&request, std::io::sink(), std::io::sink());
    let _ = std::fs::remove_file(&log);
    assert!(error.is_err());
    assert_ne!(error, Ok(ProcessEnd::Exited(0)));
}

#[test]
fn a_claimed_stop_is_not_an_exit_and_a_code_is() {
    assert_eq!(process_end(true, Some(1)), Ok(ProcessEnd::Stopped));
    assert_eq!(process_end(true, Some(0)), Ok(ProcessEnd::Stopped));
    assert_eq!(process_end(true, None), Ok(ProcessEnd::Stopped));
    assert_eq!(process_end(false, Some(0)), Ok(ProcessEnd::Exited(0)));
    assert_eq!(process_end(false, Some(1)), Ok(ProcessEnd::Exited(1)));
    assert_eq!(process_end(false, Some(12)), Ok(ProcessEnd::Exited(12)));
    assert_eq!(process_end(false, None), Err(StartError::NoExit));
}
