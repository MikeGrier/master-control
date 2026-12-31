---
description: 'How to run TLC. Loaded only when this repository has a TLA+/TLC workflow in process.'
applyTo: '**/*.tla,**/spec/**/*.cfg,tools/run-tlc*.ps1,tools/run-probes.ps1,tools/check-run-tlc*.ps1,.github/workflows/*tla*'
---

# TLA+ / TLC

Apply this file only when the hosting repository has a TLA+/TLC workflow in process,
as defined in [copilot-instructions.md](../copilot-instructions.md). If the runners or
specs named below are absent, stop. Their absence means the workflow is not in process.
Do not create them to satisfy this file.

## Layout

A spec is `<Name>.tla` with a sibling `<Name>.cfg`, in a crate's `spec/` directory.
Other configurations of that spec are `<Name>-*.cfg` beside it. A spec past the
source-module size limit is a chain of modules, each `EXTENDS` the one before it, with
the same provenance trail as source. The chain's `<Name>.tla` is a facade that extends
the last module, so runners keep that name.

## Running

Use this repository's runners, and the spec path in this repository. Do not substitute
another repository's spec path.

- One spec: `pwsh tools/run-tlc.ps1 -Spec <path-to-spec>.tla`
- Every configuration of a spec: `pwsh tools/run-tlc-all.ps1 -Spec <path-to-spec>.tla`

The single-spec runner uses the sibling `.cfg`, or `-Config`. It writes TLC's output to
`.scratch/tlc/<name>.out` and state files under `.scratch/tlc/states`, and it does not
leave TLC's generated trace-explorer spec beside the spec. Exit `0` means every
invariant and property holds. Any other exit is a failure; `12` is a safety violation.
A spec check is a gate like `cargo test`.

`run-tlc-all.ps1` runs `<Name>.cfg` and `<Name>-*.cfg`. Each configuration states the
outcome it requires in its header comment: `TLC must report <Name> violated`, `TLC must
report a deadlock`, or `every invariant and property holds`. The sweep exits non-zero
when any outcome differs, including a negative control that stops failing. A header
with no stated outcome is unchecked, not passed. `-Filter` is one comma-separated
string. `-Parallel N` runs N configurations at once.

## What a change must run

A work item that changes a spec runs the configurations that show the change, with
`-FailFast`: its controls, its witnesses, and the mains it touches. `run-tlc-all.ps1
-Changed` and `run-probes.ps1 -Changed` select what can have changed since each last
came out as required. Prefer that over a full sweep.

The full sweep, and probes, belong to the milestone boundary, and only for a milestone
that changed a spec. A probe breaks one rule in a scratch copy of the spec; the property
written for that rule must fail. A mutant that survives is a check that cannot fail.
Probes run before that boundary's sweep. A mutant whose text no longer matches is
stale: it fails the run and is never skipped. `-Check` finds those without running TLC.

## Generated files

If this repository generates configurations or timeline replays, change the table that
generates them and regenerate. Do not edit the generated file. Regenerating changes
nothing when the tables have not.

If this repository tags properties with an audience, a new property gets its tag, and
the repository's tag check is run with the spec.

## Host

TLC runs on the Windows host. Do not assume WSL has a JDK. The JDK and `tla2tools.jar`
pin, if any, is the one this repository's runners or TLC workflow record. Do not
substitute a different version, and do not download an unpinned jar.
