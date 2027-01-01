<!-- Copyright (c) Michael Grier. -->

# Design notes

Living record of decisions for this repository. Append a decision here when it is made.
Do not treat a proposal in another document as decided merely because it was discussed.

The feature inventory copied from Canopy is
[docs/Canopy-TLC-tooling.md](docs/Canopy-TLC-tooling.md). That document describes Canopy's
tools and proposes a Rust toolset. It is input. Where this note and that document
disagree, this note wins. Canopy's published tools are PowerShell. Claims in that
inventory of a Rust TLC runner are ahead of Canopy's main branch and are not a
dependency of this repository.

No runner code exists yet. The session that produced the decisions below was 2026-12-30.

## TLC run owner

### What it is

One background process owns TLC for the logged-on user. It runs as that user, in
that user's session, on Windows, Linux, and macOS. It is not a privileged system
service: not a Windows service in session 0, not a system-wide systemd unit, and
not a macOS LaunchDaemon. Clients attach to it. Clients do not start `java`.

Three clients, one owner:

- an MCP server, for an agent in the editor;
- a CLI, for an agent when MCP is down;
- a ratatui TUI, for the engineer to watch workers and the work they are doing.

`tpu-mcp` is one data point about an MCP client. It is not the architecture. MCP is
one client of the owner, not the owner.

### Decisions

1. **Replace PowerShell. Do not wrap it.** The cost being removed is the scripting
   host, not only the syntax. The inventory is the feature baseline the Rust toolset
   starts from.

2. **The owner is a per-user background process in the logged-on session.** Git
   authorization is the user's. A process running as another account cannot use it.
   On Windows that rules out a session-0 service. On Linux it rules out a system
   unit. On macOS it rules out a LaunchDaemon. The owner does not prompt. Push
   rights to the queue ref are verified before it is launched, and a launch that
   cannot push does not start.

3. **A git credential is not a Windows token.** A Windows access token is a kernel
   object: a child inherits it, and an already-running process receives it only by
   duplication or by being started again. The `gh` credential is an entry in the
   user credential store, read when git calls the helper. Two processes running as
   the same user see the same entry. Nothing is copied across the process boundary.

   The owner therefore never receives a token string, a copied PAT, `GH_TOKEN`, or a
   token on its command line. Those bypass the store, and a copied token does not
   renew. `gh` is the HTTPS credential helper, using its expiring OAuth credentials.
   A push over HTTPS refreshes when git asks the helper. A fetch refreshes only when
   git asks the helper. An anonymous fetch of a public repository does not.

4. **One writer pushes.** Refresh-token rotation can revoke the other refresher if
   the client and the owner both refresh. The owner is the writer. The client
   refreshes the store only after the owner reports that a push failed, and the
   owner then retries against the same store.

5. **Restarting the owner does not transfer a credential.** A restart exists so the
   new process can reopen the containment objects it already created. The new
   process runs as the user and reads the store. It does not inherit a token from
   the process that started it. Identity is what matters: the process must be the
   user, in the user's session, or it cannot read the store. A Windows access token
   is one platform's expression of that identity, not a credential to copy.

6. **A verb that can start or record work checks that the owner can push before the
   verb is accepted.** The negotiation is that check, then a refresh in the user
   session, then a retry. It is not a handoff of a token.

7. **Keep-alive pushes exist only while TLC is running.** The interval is 15
   minutes. That push renews the claim lease and is the status update. A claim, a
   result, or a renewal already counts, so a keep-alive is written only when nothing
   else has been pushed in the interval. While TLC is running there is always status
   to report. When nothing is running, the owner does not push. An expired token is
   then acceptable.

8. **A client that is only watching does not need the owner.** It fetches the queue
   branch itself. It does not start the owner to do that, and it does not push. If
   the fetch cannot authenticate, the watch fails and the person at the keyboard
   signs in again. Regularity is not a reason to keep a writer alive.

### Working model

These points were set down in the same session as the basis for the owner. They are
the model to build from. A later session can revise them by recording the revision
here.

**Two locks, acquired in order.** A git claim is cross-machine ownership of a queue
item. It is not a CPU assignment. The owner reserves a local slot first, then pushes
the claim. The slot is released only when the job is confirmed dead. Releasing it
because the owner restarted, while `java` is still alive, would let a second launch
share the same CPUs.

**Containment is a concept. A job object is its Windows backend.** Each run has a
named containment object that outlives the owner. Children stay in it. Killing it
kills the tree. The death of a client does not kill `java`, and the death of the
owner does not either. A restarted owner reopens the object by its stable name.

The operations are the same on every host: create, reopen, add the process, kill
the tree, and, where the OS allows it, cap memory and restrict CPUs. The backends
differ in what they can enforce:

- Windows: a named job object. Breakaway off. `KILL_ON_JOB_CLOSE` off.
  `TerminateJobObject` kills the tree. CPU and memory limits are available.
- Linux: a cgroup v2 named for the run, created through the user service manager
  when one is present. The cgroup stays while `java` is in it, so the owner can
  die and reopen it by name. `cgroup.kill` kills the tree. Memory and cpuset
  controls are available when the user has a delegated cgroup. Without that, the
  backend falls back to a process group: the tree can still be killed, and the
  missing cap is reported. It is not pretended.
- macOS: a process group, recorded by its stable name in the local ledger. The
  tree can be killed, and a restarted owner can find it. There is no job-object
  equivalent for a hard memory cap or a hard CPU pin. The slot schedule still
  applies. The status says the OS enforcement is absent.

**A slot is CPUs plus heap, assigned by the owner before the OS is asked.** Java
is told the same width with `-XX:ActiveProcessorCount` and `-workers` on every
host. That flag is the portable assignment. The OS constraint is the backstop, and
only where the backend has one. Prefer a locality domain when the topology is
visible: a CCD on Windows or Linux, a NUMA node, or an Apple performance cluster.
Do not scatter sibling threads. Where the topology is not visible, the slot is
still a count. The memory cap, on backends that have one, is a backstop above
`-Xmx`, not equal to it: `-Xss1g` reserves a large stack per thread and commits it
as used, so a limit set to the heap alone will kill a healthy run.

**The git queue is the inventory's queue.** An orphan branch, sharing no history
with source. `items/`, `claims/`, and `results/`. A fast-forward push is the
compare-and-swap. Workers never merge, because a merge can combine two claims that
a fast-forward would refuse. Checkpoints stay out of git. The original host has
first refusal on its own expired claim for a grace period, because its checkpoint
is local. Another host takes the item only after that grace, and then the run
restarts. The inventory's ten-to-twenty-minute lease is the same push as decision 7.

> **SUPERSEDED in part, 2026-12-31, by [design-notes.md](design-notes.md) "TLC jar reference".** The paragraphs below that treat the TLC jar digest as identity, and that say a mismatch against a stored TLC digest fails closed, do not describe the TLC jar. They still describe the JDK archive. The sentence that the owner does not download during a run is unchanged.

**The binary and the TLC runtime are distributed separately.** `cargo install`
builds from crates.io. `cargo binstall` downloads a prebuilt binary from a GitHub
release. Neither archive contains a JDK. A crate cannot: crates.io limits an
upload to 10 MB. Both install paths then use the same toolchain verb.

`master-control toolchain install` downloads one pinned JDK archive for the host
target and the pinned `tla2tools.jar`, checks their digests, and unpacks them in
the user cache, keyed by digest. The archive is the zip on Windows and the tar.gz
on Linux and macOS. The exe, msi, and pkg installers are not used. The owner runs
that `java` by absolute path. A system `java` is ignored. No installer, no
administrator, and no PATH change. The pin is a specific build, not a floating
major-version URL, and it travels with the binary. A new pin is a new release,
not a floating "latest". The owner does not download the toolchain itself. A verb
that needs TLC fails with the toolchain missing, and the client runs the install
in the foreground.

Two builds are offered, and a third is a required test. TLC documents only Java
11 or newer. It names no vendor. The default is the Microsoft Build of OpenJDK,
the build Canopy already pinned. It publishes archives for Windows, Linux, and
macOS, on x64 and AArch64. The alternate, selected explicitly, is Eclipse
Temurin, the Adoptium build of the same Java version. It is the build for a
person who refuses a Microsoft download. Both are GPLv2 with the Classpath
Exception, and both publish a zip or tar.gz and a checksum for each target.

Amazon Corretto is not a third install choice. It is a JDK the tool must be
shown to run correctly. The same TLC jar, the same JVM flags, and the same
outcome classification are run on a pinned Corretto archive in CI. A passing
run there is the validation. A Corretto found on `PATH` is still ignored. The
test pin is a specific build and digest, kept for the test, not offered by
`toolchain install`.

Azul Zulu, IBM Semeru, BellSoft Liberica, Oracle JDK, and the other OpenJDK
builds are not listed and are not validation targets. TLC does not prefer them.
Adding one would mean pinning it and testing it. A later vendor is a new pin,
not a path the user supplies.

The digest is the identity. The URL is only a location. Upstream TLC assets are
mutable, so a mismatch fails closed. The primary locations are the selected JDK
archive and the TLA+ release. The same bytes may also be attached to this
repository's release as a fallback. Rehosting a JDK means keeping that build's
license notice with the asset.

The README directs a person, or that person's agent, to three things: install the
binary, run the toolchain verb, and configure MCP. The MCP command is the same
binary in another mode. It attaches to the owner. It does not contain Java. The
editor list covers the common stdio MCP clients, not one product. TLAPS is a
separate toolchain and is not part of this install.

This distribution story is the working baseline. The release workflow does not yet
upload prebuilt binaries, so `cargo binstall` has no asset until that exists.

### TLC jar reference

The TLC entry names a release and a URL a tool can download. The URL is
`tlc.asset_url`. `tlc.version` distinguishes that release from an earlier
finished release and from a later one. It is not an accept or reject input:
builds of the same release share the version while the bytes behind the URL
move.

A download is checked against the digest the release reports for that asset
at the moment of the download. For this release that field is
`assets[].digest` on the GitHub release named by `tlc.release_api`. The check
answers "these bytes are what that release currently publishes." It catches a
corrupt download and a release whose asset and digest do not agree. It does
not pin last month's bytes, and it is not a second trust root. Both the API
digest and the checksum table in the release body live on the same release
and move together when the asset is replaced. There is no sidecar checksum
file and no signature beside the jar.

A digest frozen in the pin is not read. A launch does not refuse a cached jar
because it differs from a digest recorded earlier. The cache records which
jar the last successful store wrote, and a launch opens that jar and checks
the file still hashes to the digest the store recorded. A result may record
the hash of the jar that produced it. That hash is an equivalence mark for
the run, like a timestamp. It is not a fetch key, and a later run must not
follow a different jar and call the result a reproduction of the earlier one.

The owner still does not download during a run. The install verb is what
fetches the URL and performs the release-digest check. "Use a current build"
is advice to the person who runs that verb or edits the URL. It is not a
runtime lookup of the newest release, and it is not a reason to follow the
`rolling` tag or a later version when one exists. When 1.8.0 stops moving and
a later release starts, staying or following is a decision made by editing
the pin, not by the resolver.

The JDK digest remains a pin. Changing it is a breaking change. A chosen JDK
build may still be rehosted, with its license notice, when the original URL
no longer serves those bytes.

### Not decided

> **SUPERSEDED in part, 2026-12-31, by [design-notes.md](design-notes.md) "TLC jar reference".** The last bullet below is no longer true of the TLC entry. The JDK pin is still the archive this repository records.

- Whether one owner process serves every repository, or each repository has its own.
  Decided: the process runs as the user in the user session. Not decided: how many
  such processes, or where each keeps its state.
- How a client finds the running owner. The concept is a per-user local socket.
  The transport is a named pipe on Windows and a Unix socket on Linux and macOS.
  The path and the handshake are not chosen.
- The grace period after which another host may take an expired claim.
- Which CPU control each backend uses when several are available. Windows can use
  a job CPU set, an affinity mask, or processor groups. Linux can use a cpuset.
  macOS cannot hard-pin. The slot is still assigned. The control is not chosen.
- Whether TLC is read through `-tool` messages, JMX, or its log. The inventory
  prefers a structured channel. This session did not choose.
- What status is collected beyond the inventory's heartbeat. More will be collected.
  The fields are not chosen.
- Which inventory features are in the first milestone. Replacement of PowerShell is
  decided. The order of sweeps, probes, other provers, and trace tooling is not.
- The JDK and TLC pins for this repository. They are whatever this repository's
  runners record, not Canopy's pins.

## Plan: a TLA+ model of the queue

> **SUPERSEDED in part, 2026-12-31, by "Work past its lease".** Three parts of
> this plan no longer hold: check 2, where ownership is compared with the remote
> at this moment; check 4, where an item has at most one live job across all
> hosts; and step 2 of the order of work, where a lost renewal is a lost claim.
> The one-job invariant that `Queue-release.cfg` must violate is one live job
> per slot.

> **SUPERSEDED in part, 2026-12-30, by "Queue safety core".** The sentence
> below that no spec is written yet is no longer true of step 1. The rest of
> this plan is the plan for the later steps.

The git queue is the protocol worth checking before any worker is written. TLC
checking that model does not depend on the queue implementation. The
implementation is what the model is about. The infrastructure that runs the
check is a pinned `java` and a pinned `tla2tools.jar`. Using the queue service
to validate the queue model would be circular.

No spec is written yet. This is the plan for writing one.

### What the model is

One spec, `Queue`, at `crates/master-control/spec/Queue.tla`, with a sibling
`Queue.cfg`. That is the layout the runners already expect. It is hand-written
TLA+, not PlusCal. The actions are the protocol. A generated facade or a module
chain waits until the spec actually hits this repository's source-module size
limit. That limit is not recorded yet.

The model is the remote ref and each host's view of it. It is not the JSON
layout, the trace bytes, the credential store, the editor clients, or the
containment backend. A job is a boolean: alive or dead. A slot is reserved or
free. Those two locals exist only because the protocol couples them to the
push.

The remote ref is one linear history. A push is accepted only when the
pusher's parent is the current tip. There is no merge action in the safety
model. A host has a fetched tip and may hold one unpushed commit. A refused
push discards that commit and does not leave the host believing the commit
happened. Modeling only the successful compare-and-swap would hide the bug the
protocol exists to prevent: two hosts fetch the same tip, both prepare a
claim, and the loser acts on a claim the remote never accepted.

### What it must show

These are the checks. A later draft that cannot state one of them is not this
model.

1. On the remote ref, an item has at most one live claim and at most one
   result. The result commit removes the claim. A claim and a result for the
   same item are not both present.
2. A host treats itself as the owner of an item only when the remote claim
   names it. A rejected push does not confer ownership.
3. A non-original host does not take an expired claim during the original
   host's grace period. The original host may. After grace, another host may,
   and the run restarts because the checkpoint is not in git. The model records
   that restart. It does not model the checkpoint bytes.
4. At most one host has a live job for an item. Reserving a slot happens
   before the push. Losing the push releases that reservation, because no job
   was started. Restarting the owner does not release a slot whose job is
   still alive. A second host cannot start a job for that item while the first
   job lives.
5. A keep-alive push exists in the model only while a job is alive. It is the
   same push as a lease renewal. An idle host has no renewal action.

Liveness is a separate configuration, not part of the safety model. With
fairness, a finite number of hosts, and jobs that terminate, every item
reaches a result. That configuration stays small enough to finish. It is not
allowed to weaken the safety actions to make the run shorter.

### Configurations

`Queue.cfg` is the safety model: two or three hosts, one item, then a second
configuration with two items. Lease and grace are small constants, not clocks.
The original host is distinguished, so host symmetry waits until first refusal
has been checked without it.

Two negative controls sit beside it and state the invariant they must violate:

- `Queue-merge.cfg` adds a merge. The one-claim invariant must fail, which is
  why workers never merge.
- `Queue-release.cfg` releases a slot when the owner restarts while the job is
  alive. The one-job invariant must fail.

A header with no stated outcome is not a pass. That rule already applies once
a runner exists.

### Order of work

1. Write the safety core: fetch, an unpushed claim, an accepted push, and a
   rejected push. Check the ownership invariant before adding time.
2. Add the lease and the renewal push. Check that a lost renewal is a lost
   claim, not a local belief.
3. Add grace and first refusal. Check the negative merge configuration.
4. Add the slot and the job boolean. Check the negative release configuration.
5. Add the small liveness configuration last.

Each step is checked before the next step adds state. The first check does not
wait for the owner, the git queue, or the MCP server.

### How it is run

The blocker is the missing pin, not the missing service. This repository has
no runner and no recorded JDK or TLC digest. The instruction file forbids
creating those runners merely to satisfy the file, and it forbids an unpinned
download. Writing the spec does not need either.

The first run is the foreground executor below, launching the pinned `java`
on the pinned jar against this spec. That is a direct TLC run. It is not a
job submitted through the queue. The queue implementation comes after
the safety model has held. A later refinement, or a trace of the Rust owner
checked against this spec, is how the code is shown to follow the model. A
green TLC run does not prove the Rust code.

## Plan: the first TLC executor

The thing to build first is the launch path the owner will keep. It is not a
script beside the service, and it is not the service. A throwaway runner would
be finished sooner and then thrown away. The foreground command is the owner
for the length of one run. Later the background process calls the same
function. No second program starts `java`.

### What is built

One crate, the existing `master-control` crate, stops being a placeholder.
Three modules, and one command:

- `toolchain` resolves the pinned JDK and the pinned `tla2tools.jar` by
  absolute path and checks the recorded digest. It does not search `PATH`.
- `launch` builds the one JVM argument list, creates the containment object,
  starts `java` inside it, and tees both streams to the log as they arrive.
- `outcome` is the vocabulary. TLC's exit is the first classification.
  Stopped, timed out, and could not run are not a pass.
- `master-control tlc run --spec <path>` is the foreground owner. It calls
  those three and exits with TLC's code. The log goes to
  `.scratch/tlc/<name>.out`. State goes under `.scratch/tlc/states/<config>`.
  The run passes `-noGenerateSpecTE` and `-metadir`. It runs from the spec's
  directory.

The containment trait is part of this cut, not a later wrapping. On Windows
the backend is a job object with breakaway off, so ending the command kills
the tree. `KILL_ON_JOB_CLOSE` stays off only once a run is meant to outlive
the process. A foreground run may set it, because this process is the owner
and it is not coming back. The Linux and macOS backends are the process-group
fallback already recorded. They are real backends, not `cfg` stubs that fail
to compile elsewhere.

The JVM flags that are already decided travel with this command:
`-XX:ActiveProcessorCount` and `-workers` set to the slot width, `-Xmx` from
the requested heap, `-Xss1g`, and `-XX:+UseParallelGC`. A one-run command has
one slot, the whole request. It does not schedule.

### What is not built

MCP, the TUI, the local socket, the git queue, keep-alive, and the download
of a JDK the machine does not have. The queue model is what this command
checks. Implementing the queue in order to check the model would be circular.
The download verb is the same resolver pointed at the cache. It is the next
use of `toolchain`, not a requirement for a machine that already has the
pinned build.

### The pin on this machine

The installed JDK is Microsoft OpenJDK 25.0.5.1, build 25.0.5.1+2-LTS,
`JAVA_HOME` at `C:\Program Files\Microsoft\jdk-25.0.5.103-hotspot\`. The pin
records that build and a digest of the archive, not the installer path. The
resolver may use this install only when its `java` reports that build. The
reported build is the token after `(build `, before a comma, whitespace, or
the closing parenthesis, and every such line must report the same token.
The archive digest identifies the zip, not `java.exe`. The digest of
`tla2tools.jar` must match the tlc pin. A different `java` on `PATH` is
still ignored. The `tla2tools.jar` pin is a release asset and its
SHA-256, recorded before the first download. The jar is cached under the user
cache, keyed by that digest.

### Order

1. Record both pins. Refuse to launch without them.
2. `toolchain`, `launch`, `outcome`, and `tlc run`, with the Windows job
   object on the spawn path.
3. A spec small enough to prove the command: one invariant that holds, and
   one configuration that must violate. This is the runner's own check. It is
   not the queue model.
4. The queue safety core, step 1 of the queue plan, run by this command.

Steps 1 and 2 are the work that remains in the owner. Step 3 exists so a
failure is known to be the runner before the protocol model is blamed. Step 4
is the first proof. The queue plan's later steps use the same command and do
not add a second launcher.

## Outcome vocabulary

TLC's exit is the first classification. The exits the inventory already uses
are named constants. Changing a value is a breaking change. A run exits with
the code TLC returned. The runner does not rewrite it.

- Success is `0`. It is the only pass.
- A usage or toolchain error is `2`.
- Stopped by a time limit, with no violation, is `3`.
- A safety violation is `12`.

Any other TLC exit is `other` and is not a pass. Stopped, timed out, and
could not run are runner endings. They are not rewritten into a TLC exit,
and they are not a pass.

The names a caller prints are `pass`, `safety-violation`, `usage`,
`stopped-by-time-limit`, `stopped`, `timed-out`, `could-not-run`, and
`other`.

## Argument list

One builder owns the flags. The list is two groups, in this order:

1. JVM: `-XX:ActiveProcessorCount` and `-Xmx` from the slot, then `-Xss1g`,
   then `-XX:+UseParallelGC`.
2. TLC: `-workers` at the same width, then `-noGenerateSpecTE`, then
   `-metadir` and its path.

The launcher places `-jar` and the pinned jar between the groups. The
concatenated list is not an argv. A foreground run is one slot, the whole
request. It does not schedule. A zero width, a zero heap, and an empty
metadir are not a request.

## Containment backends

The operations are create, add the process, and kill the tree. A missing
control is reported. It is not reported as applied.

Windows is a job object. Breakaway stays off. `JOB_OBJECT_LIMIT_BREAKAWAY_OK`
and `JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK` are not set, and create fails if a
read-back shows either. A foreground policy may set
`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. That kill is the kernel's, including
when this process crashes. The flag stays off when the policy does not ask
for it.

A requested memory cap is applied only when the query returns the same
`JobMemoryLimit`. A requested CPU pin is `ControlNotChosen`. No pin control
is selected, so it is not `Applied`.

A name that already exists is not a second job. The handle `CreateJobObjectW`
returns for that name is closed. A process already in a job that this object
cannot nest is not added. Add does not report success in that case. Pid 0 is
refused.

Linux and macOS are a process group. The group id is the first added process.
Kill is the group, not one process. A non-positive group id is refused,
because it would signal the calling group. Kill-on-close is drop of the
owner, not a kernel flag. A crash does not kill the tree. A requested memory
cap and a requested CPU pin are `Absent`.

A process group does not persist a name, and it cannot be reopened. The
delegated cgroup backend, and the ledger that would record a process-group
name, are parked. They are not invented here.

The child's half of add, on Unix, runs after fork and before exec. That is
what keeps a grandchild out of the parent's group.

## Launch

The launcher starts the pinned `java` inside the containment it created, and
returns the exit that process produced. A start failure is not an exit.

The program and the jar must be absolute. A relative path is a start failure,
not a search of `PATH`.

On Windows the process is created suspended. It is assigned to the job before
its primary thread is resumed. The standard library's suspended-thread handle
is an unstable feature this toolchain does not enable, so the primary thread
is found with ToolHelp and resumed. If assignment fails, the process is
killed and waited for, and it is not resumed. The containment is held until
the wait returns, so kill-on-close does not replace the exit the child
produced.

On Unix the child enters its own process group after fork and before exec.
The parent also calls `setpgid`. If that call loses the race, the group is
read back and confirmed before add reports success.

Both output streams are copied to the log as bytes arrive, on threads that
run while the process runs. A log write error does not replace the exit. The
log's parent directory is created before the process starts.

A foreground run on this host was assigned to a job object and returned the
child's exit. The process-group kill has not been executed: no Linux host was
available to run it. The Linux target cross-check compiled.

## Foreground command

`master-control tlc run --spec` is the foreground command. It calls the
resolver, the launcher, and the outcome vocabulary. It is the owner for one
run. The background process later calls the same function.

The pin travels with the binary. The command does not search `PATH` for
`java`. `--java` is the program when it is present. Otherwise the program is
`JAVA_HOME/bin/java` (`java.exe` on Windows). A relative path is a usage
refusal, not a search.

The configuration file stem is the run name. The log is
`.scratch/tlc/<name>.out`. State is `.scratch/tlc/states/<name>`. Two
configurations of one spec do not share a log or a state directory. The
scratch root is the nearest ancestor of the spec that contains `.git`. A spec
outside a repository does not start.

The process working directory is the spec's directory. The spec argument is
the file name. A configuration in that directory is passed as a file name. A
configuration outside it is passed as its absolute path. TLC still receives
`-config`.

Omitted `--workers` is the process's available parallelism, and at least 1.
Omitted `--heap-gb` is 1. A width of zero or a heap of zero is not a request.

TLC's exit is the process exit. A start that produces no exit is
`could-not-run` and exit 1. That 1 is not a TLC code. The printed name is
what says this process never produced that exit. A usage or toolchain
refusal is exit 2, does not start `java`, and does not create the scratch
directory. That refusal is not TLC itself exiting 2.

`publish` stays false. This punch-through does not publish the crate.

## Witness spec

The command's own check is [Witness.tla](crates/master-control/spec/Witness.tla),
with [Witness.cfg](crates/master-control/spec/Witness.cfg) and
[Witness-violate.cfg](crates/master-control/spec/Witness-violate.cfg). It is a
finite counter. It is not the queue model.

`Witness.cfg` checks `Bound`. The counter never passes 2, and the last state
stutters, so the run is not a deadlock. The header requires every invariant
and property to hold.

`Witness-violate.cfg` checks `StillBelow`. The counter reaches 2, so that
invariant fails. The header requires TLC to report `StillBelow` violated.

A holding configuration that fails, or a violating configuration that passes,
is a runner defect. It is fixed before the queue model is blamed.

## Queue safety core

[Queue.tla](crates/master-control/spec/Queue.tla) is the remote ref and each
host's view of it. [Queue.cfg](crates/master-control/spec/Queue.cfg) is three
hosts and one item.

The actions are fetch, one unpushed claim, an accepted push, and a rejected
push. A push is accepted only when its parent is the current tip and the item
is unclaimed. The accepting host believes it owns the item in that same step.
A rejected push discards the commit and does not change belief.

A host owns an item only when the remote claim names it. That is `Ownership`.
This step has no lease, no grace, no slot, and no merge.

## Cache root

The cache root passed to `toolchain` is an absolute path. A relative root,
including an empty one, is refused. The resolver does not call
`std::path::absolute` and does not join it onto the current directory. The
caller supplies the root. A launch that receives a relative jar path is a
resolver defect, not a later check.

## Armed job handle

The console handler and the armed run share one job handle. That handle is a
`SharedHandle`: one `OwnedHandle` behind an `Arc`. The slot lock is held only
while that `Arc` is cloned or taken. `TerminateJobObject` runs after the lock
is released, on the clone. The `Arc` count is not a kernel handle count. The
kernel object stays open until the last clone drops, so clearing the slot
does not close a reference the handler already holds. The handler does not
call `DuplicateHandle`.

A handler with no armed job returns not-handled.

## One foreground stop

> **SUPERSEDED in part, 2026-12-31, by `Stop exclusion`.** While a group is reserved and not yet published, the handler claims the stop and does not chain the saved disposition. Read `Stop exclusion` before acting on the Unix chaining sentence below.

A foreground launch and the Java version probe reserve the process-wide stop slot before the child is created. A second reservation is refused. The slot is not taken after the child is already running.

On Unix the reservation installs SIGINT and SIGTERM handlers and saves the previous dispositions. Release restores those dispositions. While no group is published, the handler claims a stop and chains the saved disposition. A published group is signalled and the stop is claimed.

On Windows the probe and the launch start the primary thread suspended. The thread is resumed only after the process is in the job. Assignment failure kills and waits; it does not leave the process running outside the job.

A handler claim ends as stopped. A process exit code, including Windows exit 1, stays an exit. An exit with no code and no handler claim is not a stop.

Spec, config, and scratch paths that contain a parent component are refused before any output path is derived. The check is lexical. It does not resolve symlinks.

## Stop slot races

> **SUPERSEDED in part, 2026-12-31, by `Stop exclusion`.** The handler does not read or chain a saved disposition. Install and restore run under the install lock, so there is no freed pointer and no drain state. Read `Stop exclusion` before acting on the Unix release sentence below.

The Windows console handler claims the stop while the slot lock still covers the cloned job. `TerminateJobObject` runs after that lock is released, on the clone, whether or not the claim won. A later reservation cannot begin until the lock is released, so the claim cannot land on it.

A Unix reservation writes its saved dispositions into a new slot and publishes that slot once. It never writes a published slot. The handler holds the slot it loaded until it has copied the saved action, then releases the hold before calling a chained handler. Release waits for that hold, then restores only if the process-wide slot is still free. A newer reservation is left installed.

A saved default disposition is installed and raised, and is not replaced before the handler returns. The signal stays blocked, so it runs once on return. A saved ignore disposition is installed and is not raised. The stop handler is `SA_SIGINFO` and forwards the original info and context when the saved action has that flag.

The Java probe publishes the child's group from the parent after assignment succeeds. The child's exchange updates only the child's copy of the slot.

A TLC log is created with `create_new` and its state directory with `create_dir`, after toolchain resolve. The token carries the clock, a process counter, and the process id. An existing path is a retry, not a truncation. A parent component is still refused before resolve, and that check does not create the scratch directory.

## Stop exclusion

> **SUPERSEDED in part, 2026-12-31, by `Stop reservation identity`.** The claim is a compare-exchange of the reservation word the handler observed. A load of the group id, and a later load of the phase, are not that claim. Read `Stop reservation identity` before acting on the publish and release sentences below.

The handler does not read saved dispositions and does not chain them. Install and restore run under one lock. A new reservation cannot begin until that restore has finished, because it needs the same lock and the process-wide record is not free until then.

Saved dispositions are an `Option` owned by that lock. The handler never names them. There is no pointer for it to check.

A stop while the group is reserved and not yet published is claimed and is not chained. Chaining the saved default would kill this process while the child is still alive. Publish stores the group id, then kills that group if the stop was claimed. The handler's claim is before it reloads the record, and the store is before publish checks the claim, so one of the two sides observes the other. The parent publishes after assignment. The child's exchange updates only the child's copy.

Release stores free before it restores, still holding the lock. A handler that has not yet loaded the id does not kill. A handler kills only a positive group id that is still the armed id.

## Stop reservation identity

One process has one foreground reservation. The record is one atomic word. The high half is the reservation's generation. The low half is its state: free, reserved, reserved and already claimed, or a published group id. A published id may also be marked claimed, or held while the handler claims it.

A reservation claims the word with a compare-exchange of the exact word it observed, including that generation. A word from an earlier reservation does not match. The handler does not claim the run that reserved since, and it does not kill a group id that reservation no longer owns. A reused process id is not a match.

The handler and publish meet on that word. Publish stores the group id only by exchanging the reserved word. If the stop is already claimed, publish kills that group. If it is not, publish exchanges the phase from waiting to waiting. That exchange meets the handler's claim on the phase, so one side observes the other. A load is not that meeting, and neither is an operation a compiler can turn into a load.

Release waits while the handler holds the word, then exchanges that word for free. It does not store free over a word it has not observed. The generation stays with the freed word, so the next reservation takes a new one.

A Windows process is resumed only after it is in the job, and only when the reservation is not already claimed. A stop claimed before assignment has terminated an empty job. Assignment can still succeed. The resume is refused, and the job the process is now in is killed.

The Java probe reads the claim before it releases the reservation. A claimed stop is cancellation. The version child's status and the captured text do not start TLC. The containment object is dropped before the reservation, so a signal after the reservation is gone has the previous disposition and the tree is already dead.

## Work past its lease

A lease expires when its holder cannot renew it: the network or the remote is
down, a credential has expired, or the owner died while its `java` kept
running. The holder cannot tell whether another host has since taken the item.

Expiry does not cancel the work. Checking an item is idempotent, so running it
on two hosts duplicates the use of resources and nothing else. This rests on
that property. Work that is not idempotent must not continue past its lease,
and this queue does not carry such work.

A lease is therefore a claim on priority, not permission to run. What a host
does with its own resources is policy, and the user of that machine configures
it. What the branch accepts is protocol. It is the same for every host, and no
setting changes it.

Protocol:

- At most one claim on an item is live. Another host takes an expired claim
  only after the grace period. Every push is a fast-forward.
- A claim that still names the host can be renewed, whether or not it has
  expired.
- An item has at most one result, and the first one accepted wins. A host may
  deliver a result after another host has taken the item. That push removes the
  claim, whoever holds it.
- A host's belief that it owns an item is a statement about its last fetch, not
  about the remote at this moment.
- Two hosts may have a live job for one item. Two live jobs on one host never
  share a slot.

Policy, with its default:

| Choice | Default |
|---|---|
| A running job whose lease has expired | Keeps running, at a reduced scheduler priority |
| A job claimed but not started before its lease expired | Starts only in idle time |
| A job whose item another host has taken | Keeps running as expired work, and delivers its result if it is first |
| Use of idle time | Whenever possible |
| Power use, SSD wear, and waking the machine | No limit |

The model leaves each policy choice free, so its safety does not depend on
which policy a host uses. The settings, where they are stored, and what idle
means are not designed. They are queued in [CHECKLIST.md](CHECKLIST.md) with
the background owner.

Two facts limit what a policy can promise:

- On Linux an unprivileged process can lower its priority but normally cannot
  raise it again. A job whose lease is renewed can stay at the reduced priority
  until it ends. The owner reports that. It does not claim that the priority
  was restored.
- A lower priority yields CPU time, not memory. The job's heap stays allocated,
  so the job keeps its slot. Only ending the job frees the memory.

## Toolchain install

`master-control toolchain install` downloads the pinned toolchain into the user
cache. It is a foreground command that a person or a CI job runs. The owner
never runs it, and no run downloads anything.

It runs rarely, and fetching a file is not a problem this project needs to
solve. The command runs the system's `curl` to download and the system's `tar`
to unpack. `tar` on Windows and macOS reads a zip as well as a tar.gz. What this
project owns is which files are fetched and whether they are the right ones.

- On Windows both programs are run from the system directory by full path,
  because other tools put their own copies on `PATH`. Elsewhere they are found
  on `PATH`. A missing program is a failure that names it.
- `curl` is run with `-q`, so a user's `.curlrc` cannot turn off the certificate
  check. It is limited to `https`, including across redirects, to 5 redirects,
  and to a maximum file size. It gives up on a connection that does not open or
  that stalls. Proxies are whatever `curl` supports.
- A download goes to a uniquely named file in the cache root. This command
  computes its SHA-256, and only a match is moved into place. The jar is
  compared with the digest the release reports, and the JDK archive with the
  digest in the pin. `tar` only sees an archive that has matched.
- Upstream replaces the jar in place, so its digest and its bytes can disagree
  for a moment. On a mismatch both are read once more. Nothing else is retried.
- A failure leaves what was usable before still usable.

GitHub limits anonymous API requests by address, and CI runners share
addresses. When `GITHUB_TOKEN` is set, it is sent with the release request to
`api.github.com` and nowhere else. It is passed to `curl` on standard input, so
it is not on a command line. That request does not follow redirects. This does
not change the rule that the owner never receives a token: the install is not
the owner, and the token is not used for git.

The command exits 0 when everything is in the cache and was checked, 1 when a
fetch, a check, or a store failed, and 2 when the arguments or the pin were
refused.

An HTTPS library was the alternative. It adds a TLS stack and a C compiler to
every build for something that happens a few times a year, and the C code stops
the Linux cross-check on a Windows host.

### Toolchain install command

`master-control toolchain install` takes no flags. It reads the embedded pin,
uses the user cache, and sends `GITHUB_TOKEN` only to the release metadata
request. Standard output names the TLC release, asset and digest, followed by
`downloaded` or `already present`. It exits 0 on success. A bad verb or pin is
usage and exits 2. A fetch, check, or store failure exits 1 and is reported on
standard error.

This first verb installs the jar. The JDK install is a later item. A
`tlc run` that cannot resolve the jar tells the caller to run this command.
All command formatting stays in the top-level dispatcher so the binary has one
stdout/stderr site.
