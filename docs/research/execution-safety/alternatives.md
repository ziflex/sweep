# Which coordination model could work?

[Decision record](decisions.md) · [Evidence](experiments.md) · [API limits](native-contracts.md)

**7a.D.1 Cargo comparison.** Prefer C for a conditional Cargo design and F for current use. The [manual V1 proposal](README.md) evaluates a separately selected entry. F alone cannot satisfy V1. The
[fixture comparison](applicability.md#applying-the-alternatives) leaves
no demonstrated executable unit. Direct removal avoids a second namespace
and persistent recovery obligations. Neither convenience nor deferral
solves a wrong-object effect. All alternatives below are research only.

## A — Strict exclusion

Require independent applicable evidence of per-member origin,
continuity and regeneration. E5 shows why current membership alone
cannot supply it. Define “stopped” for this operation as quiescence of
all activities using the unit, including compiler children, build scripts,
IDE jobs and users of built binaries, with new access barred until
completion. Writer exclusion also covers aliases, mappings, open parents
and namespace creation by actors without any current handle to the unit.
Waiting for the foreground Cargo PID to exit meets neither condition.

A system that controls every entrant and drains outstanding use could
supply such a guarantee in principle. It would need to cover existing
references, future opens and renames, the full directory chain and mounts
through the last effect. No such boundary is established for an ordinary
existing project. Changing permissions would itself mutate user state and
leave questions about already-open handles. Administrative isolation,
terminating applications and privileged interposition are out of scope.

[Advisory locks](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/man/man2/flock.2) bind participants.
The published [lease implementation](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/kern/kern_descrip.c#L5084-L5157)
rejects a directory write lease, and
[open processing](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/vfs/vfs_syscalls.c#L4935-L4956) includes
lease breaking. No reviewed recursive exclusion contract follows.
[NSFileCoordinator](https://developer.apple.com/documentation/foundation/nsfilecoordinator)
coordinates access with other coordinators and registered presenters.
There is no evidence that every Cargo client or unrelated writer
participates. No privileged experiments or production locks are warranted.

## Cargo locking

B means implementing compatible coordination inside Sweep. This analysis
uses the installed `cargo -Vv` revision and the earlier Cargo
`rust-1.90.0` tag, pinned below. Only 1.100.1 was executed. The
[Cargo Book](https://doc.rust-lang.org/cargo/reference/build-cache.html)
allows distinct target and intermediate build directories. A workspace,
build target, profile and configuration can all affect the actual paths.
The dependency resolution file `Cargo.lock` provides no directory exclusion.

| Operation | Observed source behavior | Consequence |
|---|---|---|
| [1.90.0 layout](https://github.com/rust-lang/cargo/blob/840b83a10fb0e039a83f4d70ad032892c287570a/src/cargo/core/compiler/layout.rs#L155-L199) | Creates directories before taking exclusive `.cargo-lock` in the profile destination and then the distinct build destination if applicable. | Holding a known lock does not prevent all earlier effects. |
| [1.100.1 layout](https://github.com/rust-lang/cargo/blob/3acc79c0c841844675bc53a605922dbfc441e750/src/compiler/layout.rs#L227-L336) | Creates paths first. For ordinary local builds takes `.cargo-build-lock` in build/profile, shared compatibility `.cargo-lock` in target/profile, then `.cargo-artifact-lock` there when needed. The build lock is normally exclusive. Unstable fine-grained mode permits shared use unless exclusive access was requested. | A protocol for one version or one file cannot be projected to other versions, profiles, target triples or layouts. |
| [1.100.1 commands](https://github.com/rust-lang/cargo/blob/3acc79c0c841844675bc53a605922dbfc441e750/src/compiler/build_runner/mod.rs#L417-L450) | Host and requested target layouts participate. Build, test, doc, doctest and bench request the artifact lock. Check requests it for timing reports. | Missing artifact lock during ordinary check is compatible with ongoing build-directory work. |
| [1.90.0 cleaning](https://github.com/rust-lang/cargo/blob/840b83a10fb0e039a83f4d70ad032892c287570a/src/cargo/ops/cargo_clean.rs#L67-L135) and [1.100.1 cleaning](https://github.com/rust-lang/cargo/blob/3acc79c0c841844675bc53a605922dbfc441e750/src/ops/cargo_clean.rs#L51-L222) | Package-specific cleanup constructs layouts. In 1.100.1 it asks for artifact and exclusive build locking. Whole-directory and whole-profile cleanup without package specs skip that layout locking. The 1.100.1 doc-only path calls removal directly. | Even another Cargo invocation can change the tree outside the proposed protocol. The larger tool-defined cleanup scope never enlarges Sweep's selection. |

The [current wrapper](https://github.com/rust-lang/cargo/blob/3acc79c0c841844675bc53a605922dbfc441e750/src/util/flock.rs#L228-L514) may create
files and parents, first tries a lock and can wait on contention. Some
unsupported-lock results are treated as success. Its NFS detection is
platform-conditional. The [pinned Rust implementation](https://github.com/rust-lang/rust/blob/20ddd01716a87c0fcf06ae4752d85a4abc15bcdf/library/std/src/sys/fs/unix.rs#L1323-L1456)
uses `flock` on Darwin. [E4](experiments.md#e4--cargo-contention)
confirms ordinary debug contention and simultaneous release-profile
progress. A writer ignoring locks succeeded and a recreated lock name
described a second independent lock. This matters when removing the very
directory containing the coordination files.

Sweep could independently attempt nonblocking compatible locks on
already-existing, strongly identified files for a known release. Creating
missing files, interfering with holders and removing the lock objects
would change the reviewed situation. Waiting in another order across
targets or versions can create lock dependency cycles. Unknown versions,
new profiles and working through IDEs or scripts give no closed participant
set. A read-only “is locked” observation also cannot reserve future access.
Reject B as sole coordination and as a prerequisite that purports to
certify A. Cargo behavior remains lifecycle evidence only.

## C — Bounded disruption

[Proposed predicates](admission.md) could give a meaningful, testable
claim about activity observed before a specific operation. Build failure,
a rebuild and other interference can still follow. A claim that a build
can be rerun requires evidence about the particular contents. The
[documented whole-target behavior](https://doc.rust-lang.org/cargo/commands/cargo-clean.html)
does not establish that every file originated from Cargo. The
[tagging specification](https://bford.info/cachedir/spec.html) concerns
backup exclusion and includes a signature. Cargo 1.100.1 checks the tag
for an explicit target argument in the cited clean path. Even a validated
tag cannot certify the provenance of individual files. [Build scripts](https://doc.rust-lang.org/cargo/reference/build-scripts.html)
can put arbitrary outputs into their output directories. E5 demonstrates
a simpler counterexample without any tool running.

The revised [whole-unit test](purpose.md) could accommodate outputs
that are useful to regenerate differently. Require a known-use veto,
accounted coverage, exact serial effects and no automatic expansion.
Unrelated activity can continue. E6 shows that a narrow structural
screen has reach but still admits a modified file. E2 and E3 defeat
checks alone even on a previously perfect tree. No offer of execution.

## Staging and recovery

D can be combined with any coordination model. Bind both parent descriptors,
source membership and an unused destination in a verified private,
same-volume location. Require a no-replace operation and rebind the moved
object before any further effect. A collision or cross-volume condition
stops. Copy-and-delete would change identity and double the failure surface.

| Variant | Benefit | Failure and persistence cost |
|---|---|---|
| Direct | No second namespace, state or relocation. | Entry-by-entry loss can begin immediately. E2 and E3 still apply. |
| Rename then remove | Later ordinary lookups can recreate the original without selecting that new tree. | Wrong source can already have moved before verification. Open descriptors and mappings can still affect the moved object. Recursion retains both races. |
| Recoverable quarantine | Defers destruction and allows inspection of a mismatch. | Needs separate authorization to relocate, private storage, durable provenance, collision-safe restore and reconciliation of each intent and result after a crash. Cannot promise original bytes or restore over a recreated name. |
| Deferred reclamation | A later maintenance interval may be quieter. | Expired evidence and authorization cannot be reused. Persistent staged data still occupies storage. Every later purge needs new review. |

One rename cannot atomically relocate multiple units. Failure on the
second leaves the first relocated. On restart an unverified orphan must
remain untouched. Recovery would have to reconcile both locations and
their identities. A journal is a record of intent and observations, never
a portable permission. [Apple's Trash API](https://developer.apple.com/documentation/foundation/filemanager/trashitem%28at%3Aresultingitemurl%3A%29)
and [Finder behavior](https://support.apple.com/en-euro/guide/mac-help/mchlp1093/27/mac/27)
illustrate retention and later emptying. They do not supply the reviewed
identity contract and are outside Sweep's native-only operation.

## Additional precedents

[Git 2.51.0](https://github.com/git/git/blob/c44beea485f0f2feaf460e2ac87fdd5608d63cf0/builtin/clean.c#L163-L290)
uses repository-aware skips, a dry-run path, recursive inspection and
individual removal results. Preview and partial reporting transfer well.
Repository rules and path-based recursion cannot establish Cargo ownership
or prevent replacement. Apple's [removefileat](native-contracts.md#higher-level-operations-and-interruption)
illustrates why even a descriptor-taking library entry point needs source
review.

## E — Restrict the operation to entries

Compare removing only explicitly reviewed single-link regular files
while retaining all directories and all other names. Never dispatch a
directory removal. This prevents that specific recursive implicit-child
effect and leaves an observable incomplete build tree. It does nothing
for an exchanged file or moved parent. Even removing an apparently
independent dependency file can break a build. Keeping tags or lock files
does not preserve a coherent cache. Selecting files separately would need
new policy evidence, a different unit definition, selection, accounting
and authorization. [Whole-unit policy](../../policy.md#resolution) gives
no such authority. E is neither a new profile nor a fallback on failure.

## F — Continue read-only review

Keep reporting the current selection, estimates, observed interference
and uncertainty. This is the only demonstrated choice that needs no new
destructive assumption. It provides no storage release. Improvements to
context and coverage remain independently useful if direct removal stops.

## Decision matrix

All performance and maintenance costs are engineering comparisons. N is
the entry count and H the maximum depth. [Effort bounds](native-contracts.md#resource-budget)
are separate from measured 7a.1 timings.

| Alternative | Preservation and namespace | Interference and residual loss | Practical reach and cost | Complexity, portability and maintenance |
|---|---|---|---|---|
| A strict | Per-member origin plus enforced whole-tree control could protect both | Must drain and bar all users through last effect. Partial failure still possible. | No demonstrated ordinary isolation. Full history and traversal, potentially unbounded waits without refusal. | Very high. Requires qualified containment and producer integration on each platform. |
| B cooperative | Participating locks add no purpose or final-name check | Other profiles, nonparticipants, new and replaced locks escape | Some Cargo operations only. Multiple layout lookups and possible contention. | High ongoing release, platform lock and protocol tracking. |
| C direct | Hybrid purpose and exact manifest. E2/E3 remain unresolved. | Known use blocks. Hidden activity can disrupt builds or cause wrong-object loss without independent guards. | Four ordinary E6 preliminary matches, zero admissions. O(H) active chain, potentially quadratic comparisons. | High. Portable lifecycle, independent native qualification, ongoing layout and evidence maintenance. |
| D stage, quarantine or defer | New source and destination exposures, later purge still needs C's protections | Live references survive. Wrong relocation and stranded objects possible. | Same-volume move plus full later walk. Retains storage and may require durable reconciliation. | Highest with recovery. Private storage, crash behavior and restore semantics per platform. |
| E entry-only | Avoids directory calls. Still vulnerable to substitution and implicit file side effects on applicable filesystems. | Missed readers and partial cache damage, possible unrelated loss | No current unit. Fewer calls, still needs coverage and validation. | New rule, selection and effect model plus per-platform file semantics. |
| F review | No destructive effects | Historical observations can go stale | Usable today, one bounded inventory per inspection, no storage release | Existing portable analysis and native observers, no executor maintenance |

A failed destructive operation may leave partial effects in every A–E
design. Neither a favorable cost nor a recovery option resolves a veto.
