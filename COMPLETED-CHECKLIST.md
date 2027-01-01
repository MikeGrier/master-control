<!-- Copyright (c) Michael Grier. -->

# Completed checklist

Append-only archive of completed checklist groups and large items moved out of
[CHECKLIST.md](CHECKLIST.md).

## Moved 2026-12-30 -- Pin file for the TLC toolchain

### <a id="pt-1"></a>PT-1 -- Add the pin file the launcher reads, naming the JDK and TLC entries and stating that changing a digest is a breaking change. *(completed 2026-12-30 20:50:28 -05:00)*

- [x] **PT-1** -- Add the pin file the launcher reads, at
  [crates/master-control/tlc-toolchain.json](crates/master-control/tlc-toolchain.json).
  The JDK entry names the vendor, the build `25.0.5.1+2-LTS`, the archive URL,
  and the SHA-256 of that archive. The TLC entry names the release asset URL
  and the SHA-256 of `tla2tools.jar`. The file states that changing a digest
  is a breaking change.

## Moved 2026-12-30 -- JDK archive digest

### <a id="pt-2"></a>PT-2 -- Record the Microsoft OpenJDK 25.0.5.1 archive digest in the pin. *(completed 2026-12-30 20:53:46 -05:00)*

- [x] **PT-2** -- Record the Microsoft OpenJDK 25.0.5.1 archive digest in that
  pin. Hash the zip for the host target and write the digest before any launch
  accepts the install. The installed tree may be used only when `java` reports
  build `25.0.5.1+2-LTS` and the digest of the file about to run matches the
  pin. The installer path is not the pin.

The digest `0c5f4cbd780990d48727d7b65a7be042936548938b286587748f1c71415cf8ee`
is the SHA-256 of the downloaded
`microsoft-jdk-25.0.5.1-1-windows-x64.zip`. It matches the vendor checksum
file for that download. The pin states the installed-tree rule. The resolver
that enforces it is a later item.

## Moved 2026-12-30 -- tla2tools.jar digest and cache

### <a id="pt-3"></a>PT-3 -- Record the `tla2tools.jar` digest before trusting a download. *(completed 2026-12-30 21:00:03 -05:00)*

- [x] **PT-3** -- Record the `tla2tools.jar` digest before trusting a download.
  The v1.8.0 release asset was hashed and that digest written into the pin.
  The jar is stored in the user cache under a directory named by that digest.
  A mismatch, an unpinned digest, a missing file, and a corrupt cached file
  are not a launch path.

The digest `649f217632db06cd5ae2f6e4fc82a0ea0872e6471f7b6b59fe19a3e02db5abdf`
is the SHA-256 of the downloaded `tla2tools.jar`. The cache accepts a file
only when its bytes hash to the pin. The resolver that binds `java` is the
next item.

## Moved 2026-12-30 -- Resolve pinned java and jar

### <a id="pt-4"></a>PT-4 -- Resolve the pinned `java` and the pinned jar by absolute path, and refuse a missing pin, a digest mismatch, or a build that is not the pin. *(completed 2026-12-30 21:19:15 -05:00)*

- [x] **PT-4** -- Implement `toolchain` in
  [crates/master-control](crates/master-control). Resolve the pinned `java` and
  the pinned jar by absolute path. Check the recorded digest. Do not search
  `PATH`. Refuse a missing pin, a digest mismatch, and a `java` whose reported
  build is not the pin. Tests cover a matching fixture, a mismatched digest, a
  missing pin, and a `java` that is on `PATH` but is not the pin.

The reported build is the token after `(build `, before a comma, whitespace,
or the closing parenthesis. The VM line keeps `, mixed mode, sharing` in the
same parentheses; that suffix is not part of the build id. Both lines must
report the same token. The archive digest is required to be present and is
not compared to `java.exe`. A relative `java` is refused without probing.

## Moved 2026-12-30 -- Outcome vocabulary

### <a id="pt-5"></a>PT-5 -- Implement `outcome`. TLC's exit is the first classification. *(completed 2026-12-30 21:42:18 -05:00)*

- [x] **PT-5** -- Implement `outcome`. TLC's exit is the first classification.
  Use named constants, not bare integer literals, for the exits the inventory
  already uses: success, safety violation, usage or toolchain error, and
  stopped by a time limit. Stopped, timed out, and could not run are not a
  pass. Tests cover each exit and reject a mapping that treats any of the
  last three as a pass.

The named exits are success `0`, usage or toolchain error `2`, stopped by a
time limit `3`, and safety violation `12`. Any other TLC exit is `other`.
Stopped, timed out, and could not run are runner endings. They are not
rewritten into a TLC exit, and they are not a pass.

## Moved 2026-12-30 -- JVM argument list

### <a id="pt-6"></a>PT-6 -- Implement the JVM argument builder in `launch`. *(completed 2026-12-30 21:45:55 -05:00)*

- [x] **PT-6** -- Implement the JVM argument builder in `launch`. One list:
  `-XX:ActiveProcessorCount` and `-workers` at the slot width, `-Xmx` from the
  requested heap, `-Xss1g`, `-XX:+UseParallelGC`, `-noGenerateSpecTE`, and
  `-metadir`. A foreground run has one slot, the whole request. It does not
  schedule. Tests assert the list from a slot and a heap, and that the two
  TLC flags are always present.

The list is two groups. JVM flags come first. TLC flags follow. The launcher
places `-jar` and the pinned jar between the groups. A foreground run is one
`ForegroundRun`: one slot, one `-workers`, no schedule. A zero width, a zero
heap, and an empty metadir are refused. Only success is a pass.

## Moved 2026-12-30 -- Containment backends

### <a id="pt-7"></a>PT-7 -- Implement the containment backends. *(completed 2026-12-30 22:04:50 -05:00)*

- [x] **PT-7** -- Implement the containment backends. The operations are
  create, add the process, and kill the tree. On Windows the backend is a job
  object with breakaway off. A foreground run may set `KILL_ON_JOB_CLOSE`,
  because this process is the owner and is not coming back. On Linux and
  macOS the backend is a process group that can kill the tree. A missing
  memory cap or CPU pin is reported, not pretended. Those backends compile.
  They are not `cfg` stubs.

Windows is a job object. Breakaway stays off, and create fails if a read-back
shows a breakaway bit. A requested memory cap is applied only when the query
returns the same limit. A requested CPU pin is `ControlNotChosen`. A taken
name is not a second job. A process already in a job that this object cannot
nest is not added.

Linux and macOS are a process group that can kill the tree. A requested memory
cap and CPU pin are `Absent`. Kill-on-close is drop of the owner, not a kernel
flag. The delegated cgroup backend and the process-group ledger are parked in
[CHECKLIST.md](CHECKLIST.md) `PT-19` and `PT-20`. The decision is
[design-notes.md](design-notes.md) under "Containment backends".

## Moved 2026-12-30 -- Launch

### <a id="pt-8"></a>PT-8 -- Launch `java` inside the containment, tee the log, and return TLC's exit unchanged. *(completed 2026-12-30 22:30:14 -05:00)*

- [x] **PT-8** -- Implement `launch`. Create the containment object, start the
  pinned `java` inside it, and tee both streams to the log as they arrive.
  Return TLC's exit unchanged. A non-zero exit is not rewritten into success.

The program and the jar must be absolute. On Windows the process is created
suspended and assigned to the job before its primary thread is resumed. The
standard library's suspended-thread handle is an unstable feature this
toolchain does not enable, so the primary thread is found with ToolHelp. If
assignment fails, the process is killed and waited for, and it is not resumed.
The containment is held until the wait returns.

On Unix the child enters its own process group after fork and before exec.
Both streams are copied to the log as bytes arrive. A log write error does
not replace the exit. A start failure is not an exit.

A foreground run on this host was assigned to a job object and returned the
child's exit. The process-group kill has not been executed: no Linux host was
available to run it. The Linux target cross-check compiled. The decision is
[design-notes.md](design-notes.md) under "Launch".

## Moved 2026-12-30 -- Foreground command

### <a id="pt-9"></a>PT-9 -- Replace the placeholder with `master-control tlc run --spec`. *(completed 2026-12-30 22:50:44 -05:00)*

- [x] **PT-9** -- Replace the placeholder with `master-control tlc run --spec`.
  The command calls `toolchain`, `launch`, and `outcome`, and exits with TLC's
  code. The log is `.scratch/tlc/<name>.out`. State is
  `.scratch/tlc/states/<config>`. The process runs from the spec's directory.
  `publish` stays false. This punch-through does not publish the crate.

The configuration file stem is the run name, so two configurations of one
spec do not share a log or a state directory. `--java` is the program when it
is present. Otherwise the program is `JAVA_HOME/bin/java` (`java.exe` on
Windows). `PATH` is not searched. Omitted `--workers` is the process's
available parallelism, and at least 1. Omitted `--heap-gb` is 1.

TLC's exit is the process exit. A start that produces no exit is
`could-not-run` and exit 1. That 1 is not a TLC code. A usage or toolchain
refusal is exit 2, does not start `java`, and does not create the scratch
directory. That refusal is not TLC itself exiting 2. The decision is
[design-notes.md](design-notes.md) under "Foreground command".

## Moved 2026-12-30 -- Witness spec

### <a id="pt-10"></a>PT-10 -- Add a witness spec that is not the queue model. *(completed 2026-12-30 23:13:54 -05:00)*

- [x] **PT-10** -- Add a witness spec that is not the queue model. One
  configuration whose invariant holds. One configuration that must violate,
  with that outcome stated in its header comment. Place them under
  `crates/master-control/spec/` with a sibling `.cfg`, the layout in
  [.github/instructions/tla.instructions.md](.github/instructions/tla.instructions.md).

[Witness.tla](crates/master-control/spec/Witness.tla) is a finite counter.
[Witness.cfg](crates/master-control/spec/Witness.cfg) checks `Bound`, which
holds. [Witness-violate.cfg](crates/master-control/spec/Witness-violate.cfg)
checks `StillBelow` and its header requires TLC to report that invariant
violated. The decision is [design-notes.md](design-notes.md) under
"Witness spec".

## Moved 2026-12-30 -- Witness runs

### <a id="pt-11"></a>PT-11 -- Run both witness configurations with `tlc run`. *(completed 2026-12-30 23:18:21 -05:00)*

- [x] **PT-11** -- Run both witness configurations with `tlc run`. A holding
  configuration that fails, or a violating configuration that passes, is a
  runner defect. Fix the runner before writing the queue model.

[Witness.cfg](crates/master-control/spec/Witness.cfg) held: the command
printed `pass` and exited 0. [Witness-violate.cfg](crates/master-control/spec/Witness-violate.cfg)
failed as required: TLC reported `StillBelow` violated, and the command
printed `safety-violation` and exited 12. No runner defect. The two
configurations did not share a log or a state directory, and TLC wrote no
trace-explorer spec beside the spec.

## Moved 2026-12-30 -- Queue safety core

### <a id="pt-12"></a>PT-12 -- Write the queue safety core, step 1 only. *(completed 2026-12-30 23:21:04 -05:00)*

- [x] **PT-12** -- Write the queue safety core, step 1 only, as
  `crates/master-control/spec/Queue.tla` with sibling `Queue.cfg`. The actions
  are fetch, an unpushed claim, an accepted push, and a rejected push. A host
  owns an item only when the remote claim names it. A rejected push does not
  confer ownership. This step has no lease, no grace, no slot, and no merge.

[Queue.tla](crates/master-control/spec/Queue.tla) is that core.
[Queue.cfg](crates/master-control/spec/Queue.cfg) is three hosts and one item.
`Ownership` is the invariant. The decision is [design-notes.md](design-notes.md)
under "Queue safety core".

## Moved 2026-12-30 -- Queue ownership check

### <a id="pt-13"></a>PT-13 -- Run `Queue.cfg` with `tlc run`. The ownership invariant must hold. *(completed 2026-12-30 23:21:43 -05:00)*

- [x] **PT-13** -- Run `Queue.cfg` with `tlc run`. The ownership invariant must
  hold. Do not add the later queue steps in this run.

[Queue.cfg](crates/master-control/spec/Queue.cfg) held. The command printed
`pass` and exited 0. `Ownership` was not violated. No later queue step was
added for this run.

## Moved 2026-12-31 -- TLC jar reference

### <a id="pt-21"></a>PT-21 -- Stop treating a stored TLC jar digest as identity. *(completed 2026-12-31 16:42:29 -05:00)*

- [x] **PT-21** -- Stop treating a stored TLC jar digest as identity. The pin
  names the release, the download URL, and the release API. A launch opens the
  jar the last successful store recorded and checks that file against the
  digest that store wrote. A download, when install exists, checks the digest
  the release reports at that moment.

The decision is [design-notes.md](design-notes.md) under "TLC jar reference".
The JDK digest remains a pin. The install verb is still [CHECKLIST.md](CHECKLIST.md)
`PT-18`, and that item now says the TLC download is checked against the
release digest fetched then.

## Moved 2026-12-31 -- Install design

### <a id="pt-181"></a>PT-18.1 -- Record the install design. *(completed 2026-12-31 23:23:39 -05:00)*

- [x] **PT-18.1** -- Record the install design in
  [design-notes.md](design-notes.md), under a new "Toolchain install" heading.
  It settles these points, and the later items follow it:
  - The HTTPS client. Recommended: a small blocking client with a Rust TLS
    stack, so a install needs no system library and no async runtime. State
    how it finds root certificates and whether it honors a proxy.
  - Redirects. The pinned URLs redirect. Every hop must be `https`, and the
    number of hops is bounded.
  - Limits: a connect timeout, a stall timeout, and a maximum size for each
    kind of download.
  - The GitHub API limits anonymous callers by address, and CI runners share
    addresses. An optional `GITHUB_TOKEN` is sent to the API host only, is
    never forwarded across a redirect, and is never printed. It is not the
    owner's git credential.
  - Exit codes for the verb: success is 0, bad arguments are 2, and a failed
    fetch, check, or store is 1.

The decision is [design-notes.md](design-notes.md) under "Toolchain install".
The item recommended an HTTPS library. The decision is to run the system's
`curl` and `tar` instead, because the command runs rarely and a library would
add a TLS stack and a C compiler to every build. Both approaches were tried,
and `curl` met the rules. The items after this one were cut to match.

## Moved 2027-01-01 -- Curl download primitive

### <a id="pt-182"></a>PT-18.2 -- Add the curl download primitive. *(completed 2027-01-01 13:49:42 -05:00)*

- [x] **PT-18.2** -- Run `curl` as "Toolchain install" in
  [design-notes.md](design-notes.md) says: fetch a URL to a staging file, return
  its SHA-256, and remove the file on failure. Tests use a stand-in program and
  cover the arguments, a failure exit, a missing program, and a token that is
  not in the arguments.

The library reserves a new destination, starts the system `curl`, gives it the
HTTPS, redirect, time, speed, and size limits, streams an optional authorization
header through its configuration input, and hashes the completed file without
reading it all into memory. It never replaces an existing destination, and it
removes the staged file on every failure after reservation.

## Moved 2027-01-01 -- TLC jar install

### <a id="pt-183"></a>PT-18.3 -- Install the current TLC jar. *(completed 2027-01-01 14:05:55 -05:00)*

- [x] **PT-18.3** -- Install the jar. Read the release from `tlc.release_api`,
  find the asset whose name and URL are the pin's, and take its digest. Refuse
  a missing asset or a malformed digest. Download the jar unless the cache
  already holds that digest, then store it with the existing `cache_jar`. A
  cache that holds the jar but no `tlc-current` record gets the record. Tests
  cover these, one re-read after a mismatch, and a failure that leaves the
  previous jar usable. After each success `resolve` must accept the cache.

The token-bearing release request does not follow redirects; the jar request
does, with the bounded curl settings. A digest mismatch reads the release and
jar once more before failing. The installer removes its own staging files left
more than a day ago and leaves every prior usable jar and current pointer in
place on failure.

## Moved 2027-01-01 -- Toolchain install command

### <a id="pt-184"></a>PT-18.4 -- Add the toolchain install command. *(completed 2027-01-01 14:17:00 -05:00)*

- [x] **PT-18.4** -- Add `master-control toolchain install`. Move verb dispatch
  out of `tlc`. Print the release, the jar digest, and whether it was
  downloaded or already present. When `tlc run` finds no usable jar, its
  message names this command.

The top-level dispatcher keeps TLC outcomes unchanged and translates install
results into one common output value. The binary has one output site. Invalid
verbs and pins exit 2; install failures exit 1; a success names the TLC release,
asset, digest and whether the jar was downloaded or already present.

## Moved 2027-01-01 -- Acquire the TLC jar

### <a id="pt-185"></a>PT-18.5 -- Gate the install and the three TLC configurations. *(completed 2027-01-01 14:27:47 -05:00)*

- [x] **PT-18.5** -- Gate: on the Windows host, run `toolchain install` against
  the real user cache, then run `Witness.cfg`, `Witness-violate.cfg`, and
  `Queue.cfg` with `tlc run`. Nothing in the cache may be written by hand. The
  first and last must exit 0, and the second must exit 12. Run the install
  again and confirm that it does not download.

The user cache began with an old jar and no `tlc-current` record. The first
install downloaded the release's current jar, published its digest, and exited
0. The second install reported the jar already present and downloaded nothing.
`Witness.cfg` and `Queue.cfg` passed with exit 0;
`Witness-violate.cfg` reported `StillBelow` violated and exited 12.

The install design, download primitive, jar installer, and command are recorded
at [PT-18.1](#pt-181), [PT-18.2](#pt-182), [PT-18.3](#pt-183), and
[PT-18.4](#pt-184).
