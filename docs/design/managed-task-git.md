# Managed task Git proposal and evidence appendix

The sole authority is `agent-flow-v2-design.md` §7.1a. This appendix records
the proposal and verification work for that contract; it is not a second
implementation authority. It does not declare worker execution, termination,
parallel scheduling, or cleanup complete. The host-owned stage1 integration
workspace keeps its existing contract.

## Allocation

A managed task generation receives a standalone repository in the central
workspace root, with its own Git directory, index, refs and object files.
Its immutable identity includes repository, run, task, generation, base OID,
and filesystem identities. A controller-owned manifest outside the writable
workspace records the allocation. The worker cannot write that manifest,
the integration workspace, leader, shared common directory, or runtime.

The controller initializes the repository from the trusted pinned base,
without local clone hardlinks or alternates. Copying a ref name does not
copy authority over the integration ref. Worker commits and their exact
OIDs remain available, including intermediate and empty commits. Provider
state and scratch are separate from controller authority and credentials.

## Collection and import

The controller accepts a candidate only after the worker lifecycle has
proved quiescence. Supervisor death, PID reuse, missing acknowledgement,
or an unaccounted writer is unknown, not proof of termination. Unknown
generations remain preserved and cannot be reused or imported.

Privileged Git never executes inside a worker-controlled Git directory.
It must not read worker configuration, hooks, filters, alternates, grafts,
replace refs, shallow declarations or upload-pack commands. Collection
opens every source path through directory descriptors with NOFOLLOW,
checks the pinned allocation identity, and copies bounded object bytes
into a new controller-owned quarantine. Object storage is restricted to
ordinary loose-object names and pack bytes; pack indexes are regenerated.
Symlinks, foreign ownership, substituted paths, nonregular files, corrupt
objects, unsupported layouts or quota exhaustion fail closed. Publication
rechecks source identities; neither a partial copy nor an empty swapped
directory is a successful candidate.

Only controller-owned configuration and refs are used to validate copied
objects, the candidate commit, ancestry from the immutable base, and the
handoff's exact SHA. Object validation does not execute project hooks or
stage worker-controlled files. The verified object set is imported before
the controller updates a task ref. Integration checks the expected old int
HEAD under its existing lock/CAS and follows the canonical merge protocol.
An import or CAS failure preserves the task generation. Verification,
independent review and DONE predicates remain required after integration.

## Recovery and evidence

Allocation intent, published manifest and ledger allocation need explicit
crash cuts and idempotent identity checks; an existing directory is never
adopted solely because its name matches. A conflicting/replaced generation
is preserved and reported. New generations use new paths and immutable
base OIDs. Cleanup requires the canonical archive/integration/cleanliness
and ownership proofs and cannot use force removal.

The first executable guards must establish no shared object inode or
alternate, successful multi-commit/empty-commit SHA preservation, rejection
of malicious config/hook/filter and object-directory links, deterministic
directory replacement, corrupt and excessive object inputs, competing
imports with expected-int-HEAD CAS, crash recovery, and preservation of
dirty/ignored/unowned work. Actual sandbox write-denial and lifecycle
quiescence guards belong to the subsequent worker integration and are
additional requirements, not substitutes for these tests.

## Executable foundation checkpoint (9cb79eb; journal follows below)

`af_git::task` now allocates independent repositories from pinned object bytes,
collects into a fresh quarantine, and imports those validated bytes before an
atomic transaction verifies the expected integration ref and publishes the task
ref. It does not move the integration ref or replace worker commits. The source
controller repository's directory identity is captured at allocation and checked
at publication. The caller must already protect that controller repository from
worker writes and prove the worker stopped before collection.

`Limits.files` bounds enumerated object entries, including discarded pack index
sidecars, and `Limits.bytes` bounds copied compressed bytes. Only ordinary loose
objects and the declared pack layout are supported. Validation runs with an
explicit timeout; pack indexes are regenerated in controller-owned repositories.

The initial foundation checkpoint had no durable allocation journal/manifest;
the following checkpoint adds that layer. CLI entry, managed child launch,
stop/adoption proof, merge, cleanup and their lifecycle connections remain
required before a managed-worker claim.
Focused actual-Git tests cover exact multi/empty commit history, independent
inodes, executable hook/filter config isolation, poisoned pack-index replacement,
root/Git/object-directory substitution, corrupt and hardlinked or symlinked
objects, unrelated ancestry, quotas, dirty-file preservation, and expected-int
CAS. Removing either the entry-count guard or integration-ref verification has
been observed to fail its corresponding test. Native tests and Linux/Darwin
compilation are evidence for this library, not Mac runtime evidence.

## Durable allocation journal checkpoint

`af_git::task::journal` supplies a controller-owned, generation-specific journal
before launch. It locks and pins its directory/lock file, durably records the
exact source/parent/request identities, records a prepared allocation, and
publishes an immutable manifest with no replacement. Recovery accepts only the
same request and pinned identities. A directory created before its preparation
record became durable is returned as `Uncertain`; it is preserved while the
caller allocates a fresh generation. Damaged or conflicting records are errors.
Bounded records, torn unpublished staging files, and an interrupted atomic
publication link have explicit recovery behavior.

Actual child processes exit at intent/prepared/published cuts and reopen through
the public journal API. An unrecorded generation retains its dirty file while a
new generation succeeds. Removing the unknown-generation refusal or object
allocation identity check fails the respective independent filesystem oracle.
This is allocation durability only: ledger allocation, launch-once/process
ownership before first worker write, OS confinement, stop/adoption, CLI routing,
merge and cleanup remain to be connected and verified. It does not authorize
launch from an allocation manifest alone.

## Bounded review corrections

Allocation exports only the pinned base's reachable closure through trusted
controller Git. Publication exports only the validated candidate closure from
controller-owned quarantine; dangling worker objects stay private. Compressed
pack output is streamed under `Limits.bytes`; the generated pack and regenerated
index must together fit the byte and entry bounds before any shared-store write.
Collection charges all input metadata, including discarded index sidecars and
`objects/info` entries, and checks their type, ownership and link count.

Shared-store files are fully copied and synced under ignored temporary names,
then linked into their final names without replacement. Existing final files
must match the validated bytes. Partial writes leave no partial final object;
complete unreachable objects may remain after a failed ref CAS and are not
rolled back by deletion. A dispatched ref transaction with a lost result returns
`PublicationError::Unknown`; `publication_refs` observes the pinned controller's
actual task and integration refs before any recovery decision.

Before allocation returns, a bounded descriptor traversal syncs the Git-created
HEAD, config, index, refs, logs, objects and their directories, followed by the
checkout root directory. This traversal allows the declared object bounds plus
4 MiB and 4096 entries for Git metadata, with depth at most 32. The prepared
journal receipt follows those syncs. Real child exit/restart tests and a syscall
trace verify the ordering; they are not a machine power-loss experiment or Mac
runtime evidence. Managed launch, checkout recovery after machine failure and
quiescence remain subsequent integration work.

The conditional review correction checks controller connectivity with a quiet
candidate-only object traversal, while the private export keeps strict full
validation. Unrelated corrupt controller objects remain byte-identical and do
not block a valid publication. Recovery refuses symbolic refs, including
dangling aliases which Git omits from ordinary ref enumeration. Journal open
syncs the parent directory before any durable intent link; syscall evidence
continues to be distinct from a machine power-loss experiment.
