# Reading and organizing Sweep Rust

Start where a caller would look for an operation. Keep the type, the
operation and the invariant it protects close enough to read together.

## What gets checked

**Required check.** Run `cargo fmt --all --check` and
`cargo clippy --locked --all-targets --all-features -- -D warnings` with
the [pinned toolchain](../rust-toolchain.toml). [Rustfmt](../rustfmt.toml)
uses Rust 2024, four spaces and a 100-column target. Strict Clippy keeps
its existing checks, including `items_after_test_module` and
`too_many_arguments` above seven where applicable.

**Advisory diagnostic.** From the checkout, run the same audit as Linux
x86-64 and macOS arm64 CI with Python 3.11 or later.

```sh
python3 scripts/style.py
```

The [audit](../scripts/style.py) checks all targets and features for the
selected platform. It counts each lint once per file, line and column and
shows one example. Append `--details` for every location.

Only the audit adds [style settings](../scripts/clippy-style.toml) to the
[root policy](../clippy.toml). Style warnings pass. Broken tooling,
compiler errors and [denied lints](../Cargo.toml), including the read-only
guard, fail the run.

**Required spacing check.** The [spacing script](../scripts/style-spacing.sh) installs the
pinned [rust-spacing CLI](https://crates.io/crates/rust-spacing) from
crates.io with its locked dependencies on first use. It reuses the binary
under `target/rust-spacing/` and leaves global tools alone. Linux x86-64
CI blocks a PR for S001, S002 or S003 gaps at changed boundaries. It
compares GitHub's merge revision with its first parent after verifying
that its second parent is the PR head. Both parents must be available.
The full-tree summary and A001 stay advisory. Tool errors fail CI.

```sh
git fetch origin main
./scripts/style-spacing.sh check --base origin/main
```

The check includes staged and unstaged edits since the merge base.
It covers the gap, the adjacent edge lines and any attached comments or
attributes. Deleting a blank line counts. Untouched gaps and pure renames
do not block a PR. Run `git add -N` on new files to check them in full.
Exit 1 means a blocking gap and 2 means the check could not run.

Run `./scripts/style-spacing.sh check --all` to inspect the full tree.
To get a patch for your changes, run
`./scripts/style-spacing.sh fix --base origin/main > spacing.patch`.
Review any nonempty patch before applying it with
`git apply --check spacing.patch && git apply spacing.patch`.

**Review.** Apply the reading order below to changed code. Clippy can flag
an item group out of order, but cannot decide where an operation belongs
or which statements form a paragraph.

## Give each file a job

**Review.** The [component map](architecture.md#components) defines ownership.
Keep planning pure, report models distinct from rendering, `tui::app` free
of effects and native operations behind their platform interfaces.

Keep the module root easy to scan. Give a concern its own named module when
it gains independent state, invariants or reasons to change. For example,
[the explorer](../src/tui/mod.rs) has three recognizable jobs around its
entry points — managing the runtime, driving the event loop and exposing
the test harness. Keep small supporting types with their owner. Avoid
catch-all `utils` files and automatic one-type-per-file splits.

Aim for 150–300 lines when natural. Inspect production files above 400
physical lines, including any inline tests. There is no minimum.

## Put the reader's entry point in reach

**Review.** Prefer module docs, submodules, imports and re-exports,
constants, related types with their implementations, free entry points,
private helpers, then tests. Preserve macro scope, `cfg` conditions and
meaningful order among peers.

Keep inherent and trait implementations beside the type. Within an inherent
implementation, put constructors first, then public operations, accessors
and internal helpers. Keep related methods together and preserve call flow
and trait order. Distinct bounds, concrete specializations such as
[`Plan<'static>`](../src/plan/mod.rs) and platform conditions can warrant
separate implementations.

**Advisory diagnostic.** Clippy checks module groups without alphabetizing
peers and flags repeated inherent implementations in one file. For example,
in [reporting](../src/report/mod.rs), let the model lead and keep the
serialization predicate with the other helpers.

```rust
// Before
fn is_false(b: &bool) -> bool {
    !*b
}
#[derive(Debug, Serialize)]
pub struct ToolInfo {
    pub name: &'static str,
    pub version: String,
}

// After
#[derive(Debug, Serialize)]
pub struct ToolInfo {
    pub name: &'static str,
    pub version: String,
}

fn is_false(b: &bool) -> bool {
    !*b
}
```

## Read a function in paragraphs

**Review.** Leave one blank line between functions, methods, types and
implementation blocks. Separate setup, validation, processing and output.
Give a standalone `if`, `match` or loop a blank line on either side when
another statement is there. Keep comments and attributes attached. Keep
chains, match arms and compact related bindings together. Leave no empty
line just inside a brace.

The [spacing rules](https://github.com/ziflex/rust-spacing#rules) cover
sibling definitions (S001), standalone control flow (S002) and local
`let` bindings with a multiline `if`, `match`, `loop`, `async` block or
block-bodied closure as the initializer (S003). A001 flags unrelated
items between a type and its implementations for review. It never moves code.

The [plan lookup](../src/plan/mod.rs) checks identity before using an index.
Make that boundary visible.

```rust
// Before
if !Arc::ptr_eq(&self.stamp, &id.stamp) {
    return Err(Error::ForeignSelection);
}
self.items.get(id.index).ok_or(Error::CannotSelect)

// After
if !Arc::ptr_eq(&self.stamp, &id.stamp) {
    return Err(Error::ForeignSelection);
}

self.items.get(id.index).ok_or(Error::CannotSelect)
```

Aim for 20–40 lines when natural. Never remove useful whitespace or split a
coherent operation just to satisfy a metric.

**Advisory diagnostic.** Inspect functions over 80 Clippy-counted lines,
six arguments, three nesting levels or a cognitive complexity score of 25.
Clippy can count fewer lines than the physical span. The same nested
`if` can trigger a warning one level earlier inside an `impl` than in a free
function. Check local declarations after statements. Give lint exceptions
a reason and preserve reviewed safety exceptions exactly.

## Keep tests easy to find

**Review.** Keep short unit tests close. When fixtures or cases obscure the
production path, prefer a sibling `tests.rs` and finish the parent with
`#[cfg(test)] mod tests;`. Preserve private access and integration test
layout. A move can change fully qualified IDs. Follow the
[Miri inventory rules](miri.md#changing-tests) and verify discovery.

**Advisory diagnostic.** A test outside an inline test module may already
live in an integration crate or a separately gated fixture. Check its
owner before moving it.

Before submission, read from the caller again. Is the API easy to find?
Does each extraction have a name that explains its purpose? Record the
reason for any exception where the next reviewer will see it.
