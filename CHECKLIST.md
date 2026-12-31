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

- [x] **PT-5** -- Implement `outcome`. TLC's exit is the first classification. -> [completed 2026-12-30](COMPLETED-CHECKLIST.md#pt-5)

- [x] **PT-6** -- Implement the JVM argument builder in `launch`. -> [completed 2026-12-30](COMPLETED-CHECKLIST.md#pt-6)

- [x] **PT-7** -- Implement the containment backends. -> [completed 2026-12-30](COMPLETED-CHECKLIST.md#pt-7)

- [x] **PT-8** -- Launch `java` inside the containment, tee the log, and return TLC's exit unchanged. -> [completed 2026-12-30](COMPLETED-CHECKLIST.md#pt-8)

- [x] **PT-9** -- Replace the placeholder with `master-control tlc run --spec`. -> [completed 2026-12-30](COMPLETED-CHECKLIST.md#pt-9)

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
- [ ] **PT-19** -- Add the delegated cgroup v2 backend. Create, add, and kill through the user service manager when a delegated cgroup is present. Memory and cpuset are applied only when the kernel grants them. Without a delegated cgroup, the process-group backend remains the one that runs.
- [ ] **PT-20** -- Record a process-group containment by its stable name so a restarted owner can find the group. The ledger path is not chosen. Do not invent one in the process-group backend.

Not queued here, on purpose: MCP, the TUI, the local socket, the git queue
implementation, and keep-alive. Those are a later plan. Proving the launch
path does not schedule them.
