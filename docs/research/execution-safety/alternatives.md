# Which coordination model could work?

[Decision record](decisions.md) · [Evidence](experiments.md) · [API limits](native-contracts.md)

**Keep A as the current gate.** B can only reduce conflicts with
cooperating Cargo invocations. C is the most useful direction for further
read-only work, with a separate requirement for containment. D helps
separate future lookups from an old directory and introduces another
operation with its own risks. None currently justifies Task 7b.

## A — Strict exclusion

Define “stopped” for this operation as quiescence of *all* activities
using the unit, including compiler children, build scripts, IDE jobs and
users of built binaries, with new access barred until completion.
“No active writer” also covers aliases, mappings, open parent directories
and namespace creation by actors without any current handle to the unit.
Merely waiting for the foreground Cargo PID to exit meets neither condition.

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

For a future independently established unit, investigate direct,
serial, manifest-limited operations. Treat known use as a veto. Accepting
only possible build disruption buys no protection against loss of an
unrelated file. [E2 and E3](experiments.md) defeat a design consisting
only of preflight, even with per-entry checks and all tested flags.
Reject that design for implementation today.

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
review. E, a file-by-file busy/unique guard, has concrete value as a
supplement to C. Leaving directories behind would change the whole-unit
contract and still allow the E3 replacement. No new profile is proposed.

## Decision matrix

Qualitative costs assume a reviewed tree of N entries and depth H. The
current [six-unit interval](../../performance.md#task-7a1-native-inventory)
spent about 692 ms on one inventory. Repeating that inventory per entry
would dominate that workload. No executor throughput was measured.

| Dimension | A strict | B Cargo | C direct with observations | D stage or retain | E native flags alone |
|---|---|---|---|---|---|
| Data preservation | Needs separate provenance even with exclusion | No provenance proof | Conditional on independent proof | Delay can preserve a copy of the moved object until purge | No provenance proof |
| Namespace containment | Requires control of names and mounts too | Locks cover selected files | Strong detection, E2/E3 open | Source and destination both exposed | Intermediate lookup constraints |
| Writer coordination | All entrants for lifetime | Some participants | Evidence at intervals | Old handles survive | Some busy targets rejected |
| Concurrent changes | Prevent within effective boundary | Other profiles and clients continue | Stop on observed drift | Separates later original-name traffic | Checks current operand |
| Residual race | Depends on verifiable isolation | Recreated lock and names | Wrong object and implicit children | Wrong relocation plus later purge | Both demonstrated |
| Developer compatibility | No demonstrated ordinary coverage | Layout-dependent | Context and provenance currently limit reach | Requires private space and recovery UI | Hard links common even in E4 |
| macOS support | No reviewed tree primitive | Advisory primitives available | Metadata and relative calls available | Capability-dependent rename | Version and filesystem dependent |
| Native-only | Conditional on native boundary | Can mimic subsets | Yes in principle | Own staging only | Yes |
| Performance | Unbounded wait without refusal | Multiple locks and lookups | At least O(N), O(H) active descriptors, repeated listings may be quadratic | Rename plus full validation and eventual walk | Extra flags per operation |
| Complexity | High, external participation | High and version-sensitive | High evidence and outcome tracking | Highest with durable recovery | Low, inadequate alone |
| Crash behavior | Exclusion can end after partial effects | Lock lifetime ends, partial effects remain | Partial or unknown | Stranded objects and status gaps | Partial or unknown |
| Other profiles | Need separate participant proofs | Cargo-specific | Reuse lifecycle only | New retention and effect policies | Platform-specific supplement |

No option earns admission from a favorable score on another dimension.
The unresolved data and namespace guarantees are decisive.
