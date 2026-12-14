# Task 7b.0a — Manual admission evidence

[Conclusions](README.md) · [Rules](admission.md) · [Workloads](race-inventory.md#representative-selections) · [Costs](native-contracts.md#scaling-the-operation)

Assessed 2026-12-13 against [the reviewed 7b.0 proposal](https://github.com/ziflex/sweep/tree/3630425452ea74c02d5a80e417bc1b38b91a4d24/docs/research/execution-safety).
The new evidence comprises source and SDK review, version and lab inventory
checks, and portable in-memory measurements. E1–E6, 7a.1 and later Cargo
replays retain their original scope. None is a manual admission trial.

## Can the checks pass together?

**No combined pass is established.** There is no manual request in
[`qualify`](../../../src/qualify/mod.rs). Constructing a Cargo unit around
a file would change the question. Even if the machine were idle, today's
metadata and inventory summaries could not establish every mandatory
observation. The following separates public inputs from evidence Sweep
currently retains. The SDK references are for macOS 27.2. The linked
Apple sources are XNU 12377.121.6, with [limited deployment correspondence](native-contracts.md#deployment-correspondence).

| Check | Available observation | Missing proof or refusal |
|---|---|---|
| Account and namespace | Compare real and effective non-root UID, independently resolved account home, and owner IDs. Rewalk from a trusted anchor. The [live observer](../../../src/platform/darwin/live.rs) can bind raw names and strong metadata over an interval. | A redirected home cannot establish the account. [Meta](../../../src/platform/mod.rs) has mode and identities but no owner. Require scanned parent and original protection context. A later walk cannot supply missing history. |
| Effective rights | SDK `sys/attr.h` provides owner, group, mode, flags and extended security. [Current-user access](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/man/man2/getattrlist.2#L669-L689) reports read, write and execute. | It cannot settle [delete, delete-child and add-file rights](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/sys/kauth.h#L889-L904) or other principals' access. Require effective ACL evaluation including inherited grants, group membership, parent replacement and mutable ancestry. Missing, indeterminate or shared rights block. No permission repair. |
| Flags and storage | Reconcile descriptor-bound filesystem identity with both [mount samples](../../qualification.md#independent-observations-and-consolidation). Check [mount flags](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/sys/mount.h#L308-L332), [file flags](https://github.com/apple-oss-distributions/xnu/blob/ac9718fb1af618d5ce8678d0dc6e8a58f252216f/bsd/sys/stat.h#L473-L520), native attributes and call semantics. | [Disk summaries](../../../src/platform/darwin/volumes.rs) expose type, local and read-only status, insufficient for admission. Reject ignored ownership, removable, automounted, exported or unstable storage, immutable, append-only, restricted or dataless entries and unknown mandatory fields. D06c is independently open. |
| Protection and registry | The classifier and assessor can veto a registered location. [Passive comparison](../../../src/qualify/registry.rs) can establish equivalent dependencies for some Cargo requests. | A manual file needs the sibling listing, markers, nested roots and independent registry evidence. Detect known providers, sharing and sync. No established observation excludes all undisclosed sync or exports. D07c addresses only that residual after complete checks. |
| Use and visibility | The [Darwin inventory](../../../src/platform/darwin/processes.rs) can identify a matching object by allocation even through another link. It brackets resource inspection with PID lists and process identity checks. | [Coverage](../../../src/qualify/process.rs) merges causes across classes. A lost start-time validation discards pending hits. Neither per-class completeness, an unstable possible hit, nor the irrelevance of a denial can be reconstructed from those totals. |

Private, unprivileged operation without deliberate interference is a
proposed D01 assumption. It cannot fill a mandatory evidence gap.
New edits, substitution, moves and protection changes after the last
observation remain distinct D02 and D06 questions.

### Activity evidence

[7a.1](../cleanup-qualification.md#task-7a1-complete-native-workflow)
observed read and write descriptors, cwd and three mapping cases in a
controlled Cargo workload. A shared writable test mapping yielded unresolved
sharing. Under D04 a shell in the selected parent, a preview holding a
reader, an editor holding a writer or a mapped consumer would each veto
the operation **if observed**. A path prefix, idle editor or mere PID
presence is insufficient. A completed save can also replace a name.
These are applications of the rule, not measured application prevalence.

The [five historical inventories](../../performance.md#task-7a1-native-inventory)
all had gaps. The stable interval had 930 listed, 582 identified, 416
denied, one lost, 99 incomplete and zero selected hits. Counts can overlap.
The [collector](../../../src/platform/darwin/processes.rs#L96-L220)
groups access errors, disappearance or FD turnover, and other short,
malformed or bounded-out observations. PID-list changes and identity
loss add further uncertainty. No historical count partitions those causes
by resource class. Keep the [existing bounds](../../qualification.md#process-coverage).

| Interpretation of the same evidence | Result |
|---|---|
| Require zero gaps | All five fail, including the cancelled interval. |
| Exempt only independently impossible associations | No applicable exclusion proof for the stable gaps. Unrelated cwd or UID cannot rule out an inherited descriptor or mapping. |
| Model D03b for specifically accounted blind spots | Indeterminate even as a sensitivity test. Neither complete observation of each class nor absence of lost possible hits can be derived. The active child still vetoes and cancellation always stops. |

## Isolation record

**Blocked before provisioning.** Local Tart 2.42.0 reported zero local
VMs and zero cached OCI entries. No image was acquired, account created or guest booted.
No new host process survey or destructive trial ran for this study.
Ordinary repository regression tests, including the existing Cargo
workflow, supply no manual evidence. The earlier [Darwin supervisor](experiments.md#reproduction-and-isolation)
provides useful child controls, but a temporary home on the developer
account cannot qualify this study.

The following are prospective receipts. Require all of them before a
native experiment, in addition to [the research isolation requirements](../README.md#experiment-isolation).

| Gate | Independent evidence required | Current result |
|---|---|---|
| Provisioning approval | Record approved disk, CPU and memory budgets, trusted pinned Apple restore image and digest, guest build and kernel, architecture, SDK, Tart version, disposable non-root account and offline inputs. Disable automatic pruning and overwrites. | Pending. No guest identity. |
| Storage and credentials | Host launch record with guest root disk only, no shares, external devices, clipboard or remote control. Inside the guest verify mount inventory, local APFS identity and no shared filesystem. No personal accounts, secrets or real data. Detach setup media. Verify denial of credential-store and Keychain access without reading secrets. | Unverified. |
| Network | Disable guest networking. Independently verify a non-forwarding attachment, no fallback to NAT, host-only or bridging, no usable guest route or host reachability, and denied network access for the child. Use the local console. | Unverified. |
| Fixture confinement | Default-deny child, cleared environment, fresh home, temp and tool inputs. Verify allowed fixture writes and denied writes to a disposable guest control outside it. Independently check untouched sentinels. Supervise process groups with resource limits, deadlines and exit accounting. | Unverified. |
| Repeatability | Preserve a powered-off clean base. Recreate a clone per group. Verify the previous marker is absent, reproduce the fixture manifest and repeat isolation checks. Keep only sanitized results. | Unverified. |

[Versioned Tart networking options](https://github.com/openai/tart/blob/2.42.0/Sources/tart/Commands/Run.swift#L163-L188)
include an inherited datagram socket (`--net-fd`). Verify a private
endpoint that discards frames without forwarding or answering. Reject the
default shared network. Use no directory shares, even read-only. Disable
USB accessories and clipboard sharing. A launch option alone cannot
establish isolation. Failure of any gate stops that environment. A disposable local
macOS account requires **separate approval and equivalent independent
verification**, including exclusion of real user data and processes.
If neither qualifies, retain the blocker.

### File controls

**Unexecuted.** No guest OS build, bound volume capability words,
call returns or observed fixture deltas exist. The [source check](native-contracts.md#deployment-correspondence)
has not established supported deployment semantics. Do not proceed on the
basis of the SDK or a positive feature bit alone.

After applicability review, verified isolation and separate destructive
research approval, use two independent fresh parents. Give each a closed
single-link regular file and an unselected neighbor. Only the second
has an ordinary one-byte `._<name>` sentinel. Keep another control outside
the selection but inside the fixture. Record build, architecture, kernel,
SDK, volume identity, ownership, flags and returned attribute masks. Require
`ATTR_VOL_CAPABILITIES` and both valid and positive `VOL_CAP_INT_EXTENDED_ATTR`
bits for the actual parent volume before and after. Refuse unknown or
changing evidence.

Independently enumerate both parents, raw names, kinds, object identities,
link counts and sentinel integrity before and after one guarded E1 file
call per case. Record return and errno separately from effects. Expect
exactly one missing selected name, the same parent binding and unchanged
controls. Stop on failed or ambiguous calls, unexplained changes, missing
evidence or collateral loss. No fallback or retry. The paired API probe
deliberately differs from product admission, which must veto an observed
companion before dispatch. No sample supplies a universal guarantee.

### Read-only admission protocol

**Unexecuted.** Neither ordinary nor active guest profile supplied a
manual latency, memory, descriptor, coverage, cancellation or eligibility
measurement. Do not impute zero or substitute the portable timings.

- On fresh clones preserve normal logged-in desktop services. Compare
  that baseline with unrelated editor-like saves, readers and bounded
  process starts and exits on disposable data. Record actual activity
  and sandbox-induced denials separately. Keep fixture helpers' cwd and
  handles outside the selected parent except for intended controls.
- In each profile predeclare a stable file with untouched neighbor,
  pipe-gated reader, writer, mapping and parent cwd, an independently
  verified denied resource, and registry or rights drift between passes.
  If a genuine denial cannot be arranged within isolation, mark it missing.
  Use one bounded screen on each side of simulated confirmation. Record
  a blocked second phase as unattempted if the first veto ends the case.
  Never create a grant, dispatch an effect, inject clearance or poll for a pass.
- Preserve per-phase wall time, peak RSS and descriptors, inventory and
  listing counts, class completion, denial and turnover causes, positive
  and unresolved associations, first stop and cancellation latency.
  Require a stable combined positive and correct controls on real
  observations before claiming feasibility. No process arguments,
  unrelated identities, private paths or contents in the record.

A guest result applies only to its recorded virtual hardware, APFS volume,
build, account and workload. Re-establish storage behavior, process
visibility, admission and costs independently on each proposed physical
deployment. Shared version strings cannot transfer a result.
