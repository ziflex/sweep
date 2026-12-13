# Race inventory

[Native calls](native-contracts.md) · [State transitions](authorization.md) · [Outcomes](outcomes.md)

The rows below describe a proposed future operation. The common stop rule
is to issue **no further effects anywhere in the selection**, finish
recording any in-flight result and invalidate authorization. Before any
effect, report a blocker or cancellation. After an effect, preserve
partial work. If a result is unknown, preserve that uncertainty as well.
Detection is evidence that a check found a change. Prevention requires a
constraint that holds at the actual effect.

| Window | Detect | Prevent or constrain | What can escape and why it matters | Required response |
|---|---|---|---|---|
| Before review | Classifier and policy detect known protected or conflicting labels | Require [dedicated purpose and continuity](purpose.md) | Unlabelled user material and modified outputs can pass replay ([E5](experiments.md), [E6](applicability.md)) | Block without independent evidence |
| Review → qualification | Rewalk raw names, full membership, metadata, links, markers, registry and attachments | Reject new handles and mismatches | Same-observation metadata can mask changed bytes or a prior replacement | Retire changed review and rescan |
| Qualification → confirmation | Show interval, coverage and known use, invalidate on edits or new requests | Bind immutable handles and findings, no preauthorization | A user, agent or IDE can start work while reading | Repeat after confirmation, no historical shortcut |
| Confirmation → first effect | Fresh chain from root, project and unit identity, full checks across selection | Consume one grant and reject a stale binding | Root may change immediately after validation | Stop on any change or evidence loss |
| Enumeration → inspection | Bracket listings with change fields, compare exact sets and recheck bindings | Never add discovered names to the approved worklist | Transient entries can disappear, rewritten data can have indistinguishable metadata | Stop on addition, loss, incomplete read or drift |
| Retained directory → next child | Rebind each ancestor and raw parent/name relative to a trusted anchor | Retained descriptors resist redirection through a new parent | Old directory itself may have moved outside the reviewed hierarchy ([E3](experiments.md)) | Stop if original reachability cannot be shown |
| Last identity check → unlink | Compare strong object and link count immediately before the call | Single-component no-follow and applicable busy/unique flags narrow some cases | Closed single-link replacement may be removed instead. Postcheck cannot recover it | Require independent protection against the gap. Withhold operation today |
| Last empty check → directory call | Relist for zero remaining members, observe `ENOTEMPTY` on ordinary growth | No user-space recursion into new content | Implicit AppleDouble removal can consume unreviewed, even busy children ([E2](experiments.md)) | Require prevention of unreviewed effects, never retry to empty |
| Within a link group | Compare all remaining bindings, counts and strong identities before and after each step | Require protection against external link creation, exchange and unreviewed effects at dispatch | A new alias may appear and disappear, or replace another at constant count. Unique refusal prevents even intended nonfinal removals | Block unsupported groups before starting. Stop on any unexplained delta |
| Between recursive steps or units | Compare expected remaining names, directory identities, known self-effects and current coordination | Serial postorder, no concurrent effects or automatic catch-up | A write through an alias, new link, changed marker or active reader can invalidate later steps | Stop entire operation even if some independent units appear unaffected |
| Process sample → use | Detect positive FDs, cwd, mappings, weak matches, PID turnover and coverage loss | Strict protocol would need to bar new use for full interval | Hidden process or later launch may lose output or keep old bytes live | Veto known use. Treat gaps under the selected contract only |
| Mount sample → traversal or call | Check flags, device, fsid and table around transitions | Refuse observed crossings, keep verified parent descriptors | A short-lived mount or service transition can hide content or change resolution | Stop on boundary, unavailable sample or unstable enclosing mount |
| Staging check → rename → purge | Verify both parent chains, source and destination before and after | Same-volume exclusive destination protects existing destination | Substitute can move first. An old FD can write after relocation. A new tree can occupy the old name | Leave mismatched objects untouched, never chase or overwrite |
| During operation | Observe errors, coverage loss, descriptor limits, cancellation and return values | Preallocate bounded records and reserve resources before first effect | Device failure, exhaustion or interruption can leave partial work or a lost return | Stop, record what is known, avoid blind retries |
| Call return → report or crash | Record return and bounded reconciliation where possible | Never label an unconfirmed result as complete | Process loss can erase the result. A name may be recreated after success | Unknown remains unknown, fresh inventory only |
| After interruption or completion | New scan describes remaining names and current state | Expire all handles for execution | Later absence does not prove who removed a name. Storage may remain allocated | New plan, qualification and confirmation for any subsequent operation |

The [existing observation rules](../../qualification.md) already handle
many detection cases. They deliberately allow independent read-only
observations to continue after some errors. That behavior should remain
separate from the stopping rule for effects. The inventory includes
ordinary concurrent activity without relying on an attacker to explain
any required stop.
