# Multi-root review dependencies (7a.R2)

The unit at issue is the single observation retained by the selected Cargo
handle. The following inventory describes the sources of its assessment at
`0739803`. The [qualification contract](../qualification.md) owns the live
rules.

| Input | How another root can matter |
|---|---|
| Scanner | Root resolution records a resolved parent and a final component. Traversal identity deduplicates directories. Parent identity and stored bytes bind files, including distinct hard links. Unreached nested requests become separate trees. A duplicate can point at a covered node. Missing and inaccessible records can have only a lexical path. |
| Location | Every tree and matched root is an entry point. A more specific successful descent can shadow another materialization, even one of a different kind. Multiple paths to the same entry can strengthen provenance. Raw requests alone confer no authority. |
| Classifier | A registered layout can be reached through an alias, including wildcard paths. A tree spelling can supply outside or opaque context. Project discovery depends on ancestor labels, typed immediate markers and signatures, related children, exclusions and corroboration. The two layers inherit independently from their nearest providers. |
| Policy | Direct and inherited policies, roles, conflicts, coverage and enclosing units depend on those labels. Incoming attachments contribute through both the anchor and the representation's parent. Outgoing attachments fold every logical descendant. Competing views propagate conflicts in both directions. A skipped placeholder differs from an independent observation. Missing links, cycles, incomplete states and boundary evidence restrict what the fold establishes. |
| Planner | Grouping by traversal identity can block otherwise affirmative observations. A nested materialization, boundary or incomplete artifact is already ineligible. A valid request cannot be constructed from these controls. |
| Sharing | The assessor's advisory shared-allocation reason can depend on an earlier tree's unique attribution. The selection estimate uses the original link groups. Only membership, strong identities, link counts and metadata are compared live. |
| Registry and mounts | A newly applicable location can change protection even with an unchanged namespace. Both mount samples and directory status matter, including alternate spellings and same-device mounts. |
| Lifetime | The plan retains the original assessment, effective evidence, registry and scan, but no classifier. A blocked worker can outlive all of them. Node numbers have meaning only in the owning arena. |

## Why a small projection can suffice

The [contract](../qualification.md#root-context-equivalence) is intentionally
limited to the current whole-artifact profile. A potential candidate has
one observation. The project decision consumes ancestor context and
immediate typed children. A location can reach the selected namespace
through a covering entry point, an entry point inside it or a tree alias
carrying outside context. Keeping every such request and checking which
node wins each spelling preserves these inputs. Skipping an unrelated
branch cannot remove a marker from an enumerated directory. Context
directories that were listed have fresh children. Other directory entries
retain only their metadata and an unentered or excluded state.

The policy fold adds two dependencies that parent traversal alone would
miss. An attached tree can change the enclosing facts, and another view
can compete with a unit even through an alias. The request indexes the
canonical attachments once. Each unit follows incoming anchors and
representation parents, checks for outgoing observations in the unit and
compares the fresh attachment set after remapping. An independent tree
inside an artifact is already a planner blocker. Neither a second tree nor
a new spelling adds members to the selection.

For omission, spelling checks guard against shadowing and identity checks
guard against aliases. Fresh no-follow walks compare both directions of
possible containment. A separate root cannot bind a selected directory
or its ancestry, and its own parent walk cannot pass through a selected
directory. Shared ancestors such as the volume root do not connect two
sibling directories. A hard link elsewhere remains a different namespace
entry. The selected link's allocation and link count are still compared.
Observed absence outside this closure also suffices. If the observer
cannot establish separation, the request loses affirmative context.
A separate endpoint that now encloses only a verified alias is still a
conflict. A new strong binding into a projected directory can expose a
protective label. This use of a new spelling is restrictive only.

These arguments depend on the current classifier inputs and the current
planner admission rules. They do not cover arbitrary graphs, new policies
depending on sibling subtrees, simultaneous filesystem snapshots or events
between samples. A directory walk to an explicitly selected project cannot
establish what the scan would have seen inside an excluded ancestor.

## Differential controls

The portable fixtures use the normal classifier and shared planner over
the full forest. During successful replay the test oracle independently
maps candidate and provider nodes back by stored bytes, kind and strong
allocation identity. It compares complete typed evidence vectors and
assessments after that translation and removal of the unique-attribution
advisory. This catches comparisons that accidentally accept equal local
node numbers, lose inheritance distance or discard a policy contribution.
A separate control changes only inheritance distance and holds the
assessment fixed. It must fail correspondence.

| Control | Observed result |
|---|---|
| Reverse tree and request order, repeat exact and covered records, cover a file with a hard link in a second tree | Same unit and provider evidence, one projected copy. Changing the other contents, denying its listing and then removing that root leave the unit matched. |
| Project attached to its exact excluded representation through an alias | Both trees retained. Changing the observed placeholder invalidates the match. |
| Project reached below excluded ancestry | Gap reported without enumerating missing components. Protection reached through the alias remains a contradiction in both attachment fixtures, including during other drift. |
| Newly competing binding | Conflict retained. A registered protected child visible through that spelling is also reported. |
| Alias birth time missing or changed, registry changed or unavailable | The known side still blocks. A changed registry introducing opaque Cargo context also removes the candidate in the full reference. |
| Marker removal, partial listings, same-device mounts on alternate spellings | No affirmative absence from incomplete observation. Positive mount and protected findings survive other failures. |
| Independent tree inside the artifact | The scanner and planner reject selection with either cross-device setting. Existing policy tests independently cover aliases, boundaries, cycles and nested protection. |
| Cancellation during topology construction, expiration while probing another root | Cancelled or superseded slots, no completed applicable answer. The old scan can drop while the probe remains blocked. |

These are injected controls in `src/qualify/tests.rs` and
`tests/scanner.rs`. They do not demonstrate a native mount change.

### Changing root bindings (7a.R2a)

On `3a501471a3427dd54531ee897e803f791fe980c5`, an independently probed
spelling first bound to the Cargo unit and then to its descendant. Only
the first binding resolved a registered protected child.
`NoProtectedDescendants` reported `Indeterminate / CompetingObservation`
with no protection finding. A separate control bound the spelling to the
unit in both rounds with a same-device mount in the initial table.
`FilesystemBoundaryAbsent` reported `Satisfied / Matched`.

The portable regressions check the reverse binding order, duplicate
observations, an unresolved second binding, and independent registry and
namespace gaps. They also check one-sided mount applicability, descendant
and ancestor scopes, unrelated sibling mounts, enclosing mount changes,
and unavailable tables. They assert individual requirements and typed
findings alongside the requirement for a new plan.

Measured on macOS arm64 with Rust 1.100.1 in the same synthetic forest.
An allocator wrapper tracked the rise in outstanding Rust allocations
during an inspection. Times are medians of seven batches of 120 warmed
requests. Allocation peaks are medians of seven individual inspections.

| Case | Classifier runs | Total, µs | Policy phase, µs | Peak bytes |
|---|---:|---:|---:|---:|
| Separate root stays separate | 1 → 1 | 276.5 → 276.8 | 214.2 → 214.7 | 28,955 → 28,907 |
| Spelling binds to two selected directories | 1 → 3 | 289.4 → 609.5 | 225.9 → 541.1 | 29,315 → 30,729 |

Both versions used two probes of the competing spelling and two mount
samples per request. The changing case adds two restrictive replays and
1,414 bytes of measured peak allocation. Each replay reuses the same
finalized arena. The fixture measures qualification overhead independently
of native filesystem and process latency.

## Native observations

On macOS arm64 the isolated `registry_workflow` runs the production
discovery, scan, classification, assessment, plan, selection and request
with both Darwin metadata backends and opposite request orders. The
observer delegates to `Live` and counts calls. The process observer is
unavailable for this matrix. Single, disjoint, repeated, covered,
home-style and exact attached cases passed all four non-process checks.
The gap control enumerated four directories, one fewer than the exact
case, and left policy correspondence unresolved. A removed independent
root and its replacement stayed separate. Invalid configuration combined
with project replacement preserved both the registry gap and identity
contradiction.

The separate `q7a_native_workflow` used six synthetic project roots and
the real native process inventory. A stable sample associated no resources.
The active sample associated all six fixtures (working directory, read
and writable descriptors, private, shared and read mappings). Inventory
coverage was partial. Both absence claims remained indeterminate under
quiet observation. Cancellation during inventory produced cancelled
results and the descriptor census returned to four. See the
[measurements](../performance.md#multi-root-qualification) and the
[separate E5 reconciliation](execution-safety/README.md#verification-after-7ar2).
