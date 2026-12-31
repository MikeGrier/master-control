<!-- Copyright (c) Michael Grier. -->

# Checklist

Punch-through for the first TLC executor. The decisions are in
[design-notes.md](design-notes.md), under "Plan: the first TLC executor". The
feature inventory is [docs/Canopy-TLC-tooling.md](docs/Canopy-TLC-tooling.md).

This checklist builds the launch path the owner will keep, then uses it. It
does not build the service. The foreground command is the owner for one run.
The background process later calls the same function.

Unit tests belong to the item that introduces the behavior. A TLC run is the
gate for the item that adds a spec, not a separate item.

## M1 -- Pins and resolver

The launcher refuses to run until both pins exist. A version name is not an
identity.

- [x] **PT-1** -- Add the pin file the launcher reads, naming the JDK and TLC entries and stating that changing a digest is a breaking change. -> [completed 2026-12-30](COMPLETED-CHECKLIST.md#pt-1)

- [x] **PT-2** -- Record the Microsoft OpenJDK 25.0.5.1 archive digest in the pin. -> [completed 2026-12-30](COMPLETED-CHECKLIST.md#pt-2)

- [x] **PT-3** -- Record the `tla2tools.jar` digest before trusting a download. -> [completed 2026-12-30](COMPLETED-CHECKLIST.md#pt-3)

- [x] **PT-4** -- Resolve the pinned `java` and the pinned jar by absolute path, and refuse a missing pin, a digest mismatch, or a build that is not the pin. -> [completed 2026-12-30](COMPLETED-CHECKLIST.md#pt-4)

## M2 -- Launch and the foreground command

One crate stops being a placeholder. No second program starts `java`.

- [ ] **PT-5** -- Implement `outcome`. TLC's exit is the first classification.
  Use named constants, not bare integer literals, for the exits the inventory
  already uses: success, safety violation, usage or toolchain error, and
  stopped by a time limit. Stopped, timed out, and could not run are not a
  pass. Tests cover each exit and reject a mapping that treats any of the
  last three as a pass.

- [ ] **PT-6** -- Implement the JVM argument builder in `launch`. One list:
  `-XX:ActiveProcessorCount` and `-workers` at the slot width, `-Xmx` from the
  requested heap, `-Xss1g`, `-XX:+UseParallelGC`, `-noGenerateSpecTE`, and
  `-metadir`. A foreground run has one slot, the whole request. It does not
  schedule. Tests assert the list from a slot and a heap, and that the two
  TLC flags are always present.

- [ ] **PT-7** -- Implement the containment backends. The operations are
  create, add the process, and kill the tree. On Windows the backend is a job
  object with breakaway off. A foreground run may set `KILL_ON_JOB_CLOSE`,
  because this process is the owner and is not coming back. On Linux and
  macOS the backend is a process group that can kill the tree. A missing
  memory cap or CPU pin is reported, not pretended. Those backends compile.
  They are not `cfg` stubs.

- [ ] **PT-8** -- Implement `launch`. Create the containment object, start the
  pinned `java` inside it, and tee both streams to the log as they arrive.
  Return TLC's exit unchanged. A non-zero exit is not rewritten into success.

- [ ] **PT-9** -- Replace the placeholder with `master-control tlc run --spec`.
  The command calls `toolchain`, `launch`, and `outcome`, and exits with TLC's
  code. The log is `.scratch/tlc/<name>.out`. State is
  `.scratch/tlc/states/<config>`. The process runs from the spec's directory.
  `publish` stays false. This punch-through does not publish the crate.

## M3 -- First proofs

The witness spec proves the command. The queue spec is the first protocol
check. A failure of the witness is a runner defect, and it is fixed before
the queue model is blamed.

- [ ] **PT-10** -- Add a witness spec that is not the queue model. One
  configuration whose invariant holds. One configuration that must violate,
  with that outcome stated in its header comment. Place them under
  `crates/master-control/spec/` with a sibling `.cfg`, the layout in
  [.github/instructions/tla.instructions.md](.github/instructions/tla.instructions.md).

- [ ] **PT-11** -- Run both witness configurations with `tlc run`. A holding
  configuration that fails, or a violating configuration that passes, is a
  runner defect. Fix the runner before writing the queue model.

- [ ] **PT-12** -- Write the queue safety core, step 1 only, as
  `crates/master-control/spec/Queue.tla` with sibling `Queue.cfg`. The actions
  are fetch, an unpushed claim, an accepted push, and a rejected push. A host
  owns an item only when the remote claim names it. A rejected push does not
  confer ownership. This step has no lease, no grace, no slot, and no merge.

- [ ] **PT-13** -- Run `Queue.cfg` with `tlc run`. The ownership invariant must
  hold. Do not add the later queue steps in this run.

## M3+ -- After the punch-through

Parked, not pending. The milestone that needs an item graduates it.

- [ ] **PT-14** -- Add the lease and the renewal push to `Queue`, and check that a lost renewal is a lost claim.
- [ ] **PT-15** -- Add grace and first refusal, and the merge configuration that must violate the one-claim invariant.
- [ ] **PT-16** -- Add the slot and the job boolean, and the release configuration that must violate the one-job invariant.
- [ ] **PT-17** -- Add the small liveness configuration, without weakening the safety actions.
- [ ] **PT-18** -- Point `toolchain` at the user cache so a machine without the pinned JDK can install it. The owner still does not download during a run.

Not queued here, on purpose: MCP, the TUI, the local socket, the git queue
implementation, and keep-alive. Those are a later plan. Proving the launch
path does not schedule them.
