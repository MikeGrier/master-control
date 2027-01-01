<!-- Copyright (c) Michael Grier. -->

# Checklist

The first TLC executor exists. This checklist makes it usable from a clean
machine, keeps it checked in CI, and then grows the queue model. The decisions
are in [design-notes.md](design-notes.md). The feature inventory is
[docs/Canopy-TLC-tooling.md](docs/Canopy-TLC-tooling.md). The finished
punch-through, milestones M1 through M4, is in
[COMPLETED-CHECKLIST.md](COMPLETED-CHECKLIST.md).

Work the items in the order written. Each one depends only on items above it.
Unit tests belong to the item that introduces the behavior, and no unit test
uses the network. A TLC run is the gate for an item that changes a spec or
the launch path. Such an item is not checked on unit tests alone.

An `ODI` item is an open decision. It is finished when the decision is in
[design-notes.md](design-notes.md), and the items after it may then start.

## M6 -- Acquire the JDK

After this milestone a machine with no Java can run TLC.

- [ ] **PT-18.6** -- Give the pin one Microsoft OpenJDK entry per target:
  Windows, Linux, and macOS, each on x64 and AArch64. Each entry has the
  archive URL, the SHA-256, the reported build, and the path of `java` inside
  the archive. Compare each downloaded archive with the vendor's checksum file
  before writing its digest. A host with no entry is refused by name.

- [ ] **PT-18.7** -- Install the JDK: download it, check its digest, unpack it
  with `tar` into a staging directory, check that its `java` reports the pinned
  build, and rename the directory to the archive digest. An existing directory
  of that name is reused. Tests cover a wrong digest, a failed unpack, a wrong
  build, and a second install.

- [ ] **PT-18.8** -- Make `toolchain install` install both, and choose `java` in
  this order: `--java`, then the installed JDK, then `JAVA_HOME`. An unrelated
  `JAVA_HOME` then cannot break a machine that has run the install. Every
  choice must still report the pinned build, and `PATH` is still not searched.
  Supersede the matching paragraph of "Foreground command" in
  [design-notes.md](design-notes.md).

- [ ] **PT-18.9** -- Gate: on the Windows host, with `JAVA_HOME` unset and an
  empty cache, run `toolchain install` and then the three configurations. The
  outcomes are those of PT-18.5, and the log must show the installed JDK.

## M7 -- Check every configuration, in CI

The comparison with the required outcome belongs in the tool, not in a CI
script. The sweep rules are in
[docs/Canopy-TLC-tooling.md](docs/Canopy-TLC-tooling.md) under "Sweeps".

- [ ] **PT-22** -- Read TLC through `-tool`. Exit 12 says that some property
  failed, not which one. In this mode TLC wraps each message in a block with a
  numeric code, and the invariant violation block names the invariant. Parse
  the blocks, name the codes as constants, and expose the violated name and a
  deadlock. Keep the raw stream in the log and print readable text to the
  console. An unknown code is passed through, not an error. Tests use captured
  output. Record the decision and close the matching "Not decided" bullet in
  [design-notes.md](design-notes.md).

- [ ] **PT-23** -- Add `master-control tlc check --spec <path>`. It runs
  `<Name>.cfg` and every `<Name>-*.cfg` in order and compares each with the
  outcome its header states: a named violation, a deadlock, or every invariant
  and property holds. It fails on any mismatch, on a violation of a different
  name, and on a run that stopped, timed out, or could not start. A header with
  no stated outcome is reported as unchecked and fails the command. Tests use
  the launch witness for each of these.

- [ ] **PT-24** -- Gate: run `tlc check` on `Witness.tla` and `Queue.tla`. Then
  show that it can fail: with a scratch copy whose header states the wrong
  outcome, it must report the mismatch.

- [ ] **PT-25** -- Add a CI job on Windows and Linux that builds the tool, runs
  `toolchain install`, and runs `tlc check` on every spec. Cache the JDK by its
  archive digest. Always fetch the jar, because its bytes move. The job prints
  the jar digest, so a failure caused by a new upstream build can be told from
  one caused by a change here. This is the first real TLC run on Linux. Fix
  what it finds in the layer that is wrong.

- [ ] **PT-26** -- Update
  [.github/instructions/tla.instructions.md](.github/instructions/tla.instructions.md)
  to name `tlc run` and `tlc check` in place of the PowerShell runners, which
  this repository does not have. Add both commands and `toolchain install` to
  [DEVELOPMENT.md](DEVELOPMENT.md).

## M8 -- Release the working tool

Version 0.1.1 is published, but it has no way to acquire the jar.

- [ ] **PT-27** -- Stop publishing `launch-witness`. It is a test program, and
  `cargo install` puts it on the user's path beside `master-control`. Keep it
  available to the integration tests. Confirm with an install to a scratch
  root that only `master-control` is installed.

- [ ] **PT-28** -- Add a README to the crate and name it in the manifest. It
  covers installing the binary, running `toolchain install`, a first `tlc run`,
  the exit codes, and where the cache and logs are. It states that the jar is
  the release's current build, not a fixed one.

- [ ] **PT-29** -- Release it. release-please reads only conventional commit
  subjects, so a commit it must see starts with `feat:` or `fix:` and can still
  name its milestone. Merge the release pull request it opens. Gate: with an
  empty cache and a scratch install root, install the published version from
  crates.io, run `toolchain install`, and run `Witness.cfg`.

## M9 -- Queue model: leases and grace

Steps 2 and 3 of "Plan: a TLA+ model of the queue". The first two items
prepare the step 1 model, because later steps cannot be checked on it as it
is.

- [ ] **PT-30** -- Show that `Ownership` can fail. Add `Queue-optimistic.cfg`,
  whose specification lets a host believe it owns an item when it prepares the
  claim. It must report `Ownership` violated. The bad action is in its own
  specification, so the safety actions do not change. Also supersede the
  sentence in "Queue safety core" that says a push is accepted only when the
  item is unclaimed. The model accepts on the parent alone, as git does.

- [ ] **PT-31** -- Change the state so later steps are finite and can fail.
  - `tip` counts pushes. A renewal repeats, so that count would never stop.
    Record only whether each host's view and prepared commit are still current.
  - `remoteClaim` maps an item to one host, so two claims cannot be written
    down and a one-claim invariant could never fail. Record the set of hosts
    that claim the item.
  - State the one-claim invariant. `Ownership` keeps its meaning, and both
    configurations keep their outcomes.

- [ ] **PT-32** -- Add `Queue-two-items.cfg`: two or three hosts and two items.
  Every invariant must hold. A push for one item makes a prepared claim on the
  other stale, which one item cannot show.

- [x] **ODI-1** -- Decide what a holder does when its lease runs out unrenewed.
  Decided in [design-notes.md](design-notes.md) under "Work past its lease".

- [ ] **PT-14** -- Add the lease and the renewal push to `Queue`. Expiry does not
  clear the holder's belief or stop its work, and a claim that still names the
  host can be renewed after it expires. A renewal refused because another item
  moved the branch is retried. Restate `Ownership` against the host's last
  fetch. Add `Queue-lost-renewal.cfg`, in which a host counts a refused renewal
  as a success. It must report `Ownership` violated. Record how the model
  represents time.

- [ ] **PT-15** -- Add grace and first refusal. The original host may renew its
  expired claim during grace. Another host may take it only after grace, and
  its run restarts. Until its next fetch the original host still believes it
  owns the item, and the model must reach that state. Add `Queue-merge.cfg`, in
  which a merge keeps both claims. It must report the one-claim invariant
  violated.

## M10 -- Queue model: jobs, results, and liveness

Steps 4 and 5 of the same plan.

- [x] **ODI-2** -- Decide whether a host may deliver a result after another host
  has taken its item. The protocol permits it and the first result wins. Whether
  a host does so is its policy. Decided in [design-notes.md](design-notes.md)
  under "Work past its lease".

- [ ] **PT-16** -- Add the slot and the job boolean. A slot is reserved before
  the push and released when the push is lost. An owner restart does not
  release the slot of a live job. Renewals exist only while a job is alive. The
  invariant is one live job per slot. Two hosts may each have a live job for
  one item, and the model must reach that state. Add `Queue-release.cfg`, in
  which a restart releases the slot. It must report that invariant violated.
  Every choice that policy makes, such as stopping a job or not starting one,
  is a free choice in the model, so the invariants hold under any policy.

- [ ] **PT-33** -- Add the result push: one commit that adds the result and
  removes the claim, whoever holds it. A host whose item was taken may push its
  result or may stop. An item has at most one result, and never both a claim
  and a result. Add a control that pushes the result without removing the
  claim. It must violate that invariant.

- [ ] **PT-17** -- Add the small liveness configuration. With fairness, finitely
  many hosts, and jobs that end, every item reaches a result. Fairness is added
  beside the safety actions and does not weaken them. It assumes a policy that
  eventually runs claimed work, and the header says so. Use no state constraint,
  because it can hide a liveness failure. Add a control without fairness that
  must fail.

## M11 -- The other JDKs

Decided in [design-notes.md](design-notes.md) under "Working model".

- [ ] **PT-34** -- Offer Eclipse Temurin as the explicit alternate to
  `toolchain install`, with the same targets, checks, and cache layout as the
  default. Record how a run chooses between two installed JDKs.

- [ ] **PT-35** -- Validate Amazon Corretto in CI with a pinned build and digest.
  Run `tlc check` on it and require the same outcomes. It is a test pin, and
  `toolchain install` does not offer it.

## M10+ -- The background owner

Parked, not pending. These belong to the background owner, whose plan is not
written. That plan graduates them.

- [ ] **PT-19** -- Add the delegated cgroup v2 backend. Create, add, and kill through the user service manager when a delegated cgroup is present. Memory and cpuset are applied only when the kernel grants them. Without a delegated cgroup, the process-group backend remains the one that runs.
- [ ] **PT-20** -- Record a process-group containment by its stable name so a restarted owner can find the group. The ledger path is not chosen. Do not invent one in the process-group backend.
- [ ] **PT-37** -- Design the configurable policy listed in [design-notes.md](design-notes.md) under "Work past its lease": the settings, their defaults, where they are stored, and what idle means on each host.
- [ ] **PT-36** -- Implement the default policy for work past its lease: lower a running job's scheduler priority at expiry, restore it on renewal where the host allows, report when it could not be restored, and start expired work only in idle time. Every choice is read from the policy in PT-37, not written into the scheduler.

Not queued here, on purpose: MCP, the TUI, the local socket, the git queue
implementation, and keep-alive. They need the owner's plan, and the git queue
also waits for the model in M9 and M10 to hold.
