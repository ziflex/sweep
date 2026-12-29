//! What each platform offers: the parser is the same everywhere, but help
//! describes the running platform and routes it does not offer are refused
//! before any dependency (provider, discovery, terminal) is used.

use super::{Cli, Cmd, Fail, ScanInput, Traversal, usage};
use crate::platform::Platform;
use clap::CommandFactory;

const LINUX_ABOUT: &str = "Storage analysis and interactive cleanup for developer machines";

const LINUX_LONG_ABOUT: &str =
    "sweep measures where storage goes on Linux. Reports are read-only. Only an explicitly confirmed interactive Sweep permanently deletes selected entries.

On an interactive terminal, sweep opens the explorer on the default targets
(XDG directories, package managers, toolchains, AI tool data, temporary
directories). When output is redirected, or with report options such as
--json or --depth, it prints the report instead (same as 'sweep scan').
'sweep --home' covers your whole home directory instead of the default targets.
'sweep targets' lists the default targets. 'sweep explore PATH...' and
'sweep scan PATH...' work on directories you name, 'sweep files [PATH...]'
lists the largest files, 'sweep artifacts [PATH...]' labels what tools and
projects keep there, 'sweep plan [PATH...]' describes potential Cargo
cleanup units (default: your home directory) and 'sweep disk' reports
filesystem capacity.";

const LINUX_EXAMPLES: &str = "Examples:
  sweep
  sweep --home
  sweep --no-theme
  sweep --json
  sweep explore ~/src
  sweep scan ~/src --depth 2
  sweep files ~/Downloads --older-than 30d --min-size 100MiB --top 20
  sweep artifacts ~/src --ecosystem rust,node
  sweep plan ~/src --json
  sweep disk";

const LINUX_EXPLORE: &str = "Examples:
  sweep explore
  sweep explore --home
  sweep explore --home --newer-than 1w
  sweep explore ~/Downloads --age-source tree --newer-than 7d --min-size 100MiB
  sweep explore ~/src
  sweep explore --no-theme ~/src
  sweep explore ~/src ~/.cache --exclude node_modules

Keys: arrows/hjkl navigate, Enter opens, Space selects, m switches the measure.
O changes scan scope, / filters names, f sets filters, F searches, s sorts,
I focuses Details, ? shows all keys, q quits. W reviews marked entries
on writable local ext4 for permanent deletion with explicit confirmation. Cargo
Review only describes Cargo units. Requires an interactive terminal.";

const LINUX_FILES_EXAMPLES: &str = "Examples:
  sweep files ~/Downloads --older-than 30d --min-size 100MiB --top 20
  sweep files ~/src --top 20 --sort logical";

const LINUX_SCAN_EXAMPLES: &str = "Examples:
  sweep scan
  sweep scan --home
  sweep scan ~/src ~/.cache
  sweep scan ~/.cache --depth 3 --top 30
  sweep scan --min-size 100MB --json
  sweep scan ~/Downloads --sort tree-modified --depth 1
  sweep scan ~/Downloads --older-than 7d --newer-than 30d --depth 2 --json";

const LINUX_PLAN: &str =
    "With no paths, scans your home directory. Only recognized Cargo build output
can be a potential cleanup unit. Diagnostic counts cover the full plan.
Detailed rows prioritize potential units, then blocked and excluded profile units.
On Linux the plan only describes: live qualification and removal are not available.";

const LINUX_DISK: &str =
    "Report free space, capacity and usage for the filesystem containing each path.
Without arguments: the filesystem holding your home directory plus local
filesystems mounted at or below /media, /mnt and /run/media/$USER.

Free now is what an unprivileged user can write (statvfs f_bavail). Space
reserved for the superuser is in neither Free now nor Used; user and group
quotas are not reflected. Mounts of the same device share space: do not add
their figures.";

/// `artifacts` examples and names for Linux: only the ecosystems whose
/// rules can describe something there.
fn linux_artifacts_help() -> String {
    let ecosystems: Vec<&str> = crate::classify::Ecosystem::offered(Platform::Linux)
        .iter()
        .map(|e| e.as_str())
        .collect();
    format!(
        "Examples:
  sweep artifacts ~/src
  sweep artifacts ~ --ecosystem rust,node --min-size 500MB
  sweep artifacts ~/src --group-by kind --json
  sweep artifacts ~ --unclassified --min-size 1GB

Ecosystems: {}.
Kinds: {}.",
        ecosystems.join(", "),
        crate::classify::Kind::names()
    )
}

/// The parser with help for `platform`. macOS keeps the derived text.
pub(super) fn command(platform: Platform) -> clap::Command {
    let scan_sort = |a: clap::Arg| {
        a.help("Sort by allocated or logical size, or tree-modified (newest first). Independent of --age-source.")
    };

    let cmd = Cli::command()
        .mut_arg("sort", scan_sort)
        .mut_subcommand("scan", |s| s.mut_arg("sort", scan_sort))
        .mut_subcommand("files", |s| {
            s.mut_arg("older_than", |a| {
                a.help("Own modification time strictly before scan start minus AGE (e.g. 12h, 30d, 2w)")
            })
        });

    match platform {
        Platform::Darwin => cmd,
        Platform::Linux => linux(cmd),
    }
}

fn linux(cmd: clap::Command) -> clap::Command {
    fn hide_flags(a: clap::Arg) -> clap::Arg {
        match a.get_id().as_str() {
            "cross_devices" => a.hide(true),
            _ => a,
        }
    }
    cmd.about(LINUX_ABOUT)
        .long_about(LINUX_LONG_ABOUT)
        .after_help(LINUX_EXAMPLES)
        .mut_args(hide_flags)
        .mut_subcommands(|s| {
            let s = s.mut_args(hide_flags);
            match s.get_name() {
                "scan" => s.after_help(LINUX_SCAN_EXAMPLES),
                "artifacts" => s.after_help(linux_artifacts_help()),
                "plan" => s.after_help(LINUX_PLAN),
                "disk" => s.long_about(LINUX_DISK),
                "explore" => s.after_help(LINUX_EXPLORE),
                "files" => s.after_help(LINUX_FILES_EXAMPLES),
                _ => s,
            }
        })
}

/// The flags of a route that a platform may not offer.
#[derive(Debug, Default, PartialEq, Eq)]
struct Flags<'x> {
    metadata_backend: Option<&'x str>,
    cross_devices: bool,
}

impl<'x> Flags<'x> {
    fn of_input(i: &'x ScanInput) -> Flags<'x> {
        Flags {
            metadata_backend: i.metadata_backend.as_deref(),
            cross_devices: i.cross_devices,
        }
    }

    fn of_traversal(t: &'x Traversal) -> Flags<'x> {
        Flags::of_input(&t.input)
    }

    fn of(cli: &'x Cli) -> Flags<'x> {
        match &cli.cmd {
            None => Flags::of_traversal(&cli.scan.common),
            Some(Cmd::Scan { args, .. }) => Flags::of_traversal(&args.common),
            Some(Cmd::Files { common, .. }) => Flags::of_input(&common.input),
            Some(Cmd::Artifacts { common, .. }) => Flags::of_traversal(common),
            Some(Cmd::Plan { input, .. }) => Flags::of_input(input),
            Some(Cmd::Explore { args, .. }) => Flags {
                metadata_backend: args.metadata_backend.as_deref(),
                cross_devices: args.cross_devices,
            },
            Some(Cmd::Targets { .. } | Cmd::Disk { .. } | Cmd::Version) => Flags::default(),
        }
    }
}

/// Refuses, as a usage error, what `platform` does not offer. Every route
/// exists on both platforms; Linux lacks two flags.
pub(super) fn gate(platform: Platform, cli: &Cli) -> Result<(), Fail> {
    let flags = Flags::of(cli);
    if flags.metadata_backend.is_some() && !platform.metadata_backends() {
        return Err(usage(format!(
            "--metadata-backend is not available on {}",
            platform.name()
        )));
    }

    if let Some(name) = flags.metadata_backend {
        name.parse::<crate::platform::DarwinBackend>()
            .map_err(usage)?;
    }

    if flags.cross_devices && !platform.cross_devices() {
        return Err(usage(format!(
            "--cross-devices is not available on {}: a scan stays on the filesystem of each path; name a mounted filesystem's path to scan it",
            platform.name()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::FromArgMatches;

    fn parse(platform: Platform, args: &[&str]) -> Cli {
        let m = command(platform)
            .try_get_matches_from(std::iter::once("sweep").chain(args.iter().copied()))
            .unwrap();
        Cli::from_arg_matches(&m).unwrap()
    }

    fn refusal(platform: Platform, args: &[&str]) -> Option<String> {
        match gate(platform, &parse(platform, args)) {
            Ok(()) => None,
            Err(Fail::Usage(m)) => Some(m),
            Err(Fail::Exit(code, m)) => panic!("not a usage error: {code} {m}"),
        }
    }

    #[test]
    fn darwin_offers_every_route() {
        for args in [
            &[][..],
            &["scan"],
            &["--home", "--cross-devices"],
            &["scan", "/x", "--cross-devices", "--probe"],
            &["explore", "--metadata-backend", "bulk"],
            &["files", "/x"],
            &["artifacts"],
            &["plan", "--cross-devices"],
            &["targets", "--probe"],
            &["disk"],
            &["version"],
        ] {
            assert_eq!(refusal(Platform::Darwin, args), None, "{args:?}");
        }
    }

    #[test]
    fn linux_refuses_darwin_only_flags_on_every_route() {
        for args in [
            &["--metadata-backend", "bulk"][..],
            &["scan", "/x", "--metadata-backend", "fstatat"],
            &["explore", "/x", "--metadata-backend", "bulk"],
            &["files", "/x", "--metadata-backend", "bulk"],
            &["artifacts", "/x", "--metadata-backend", "bulk"],
            &["plan", "/x", "--metadata-backend", "bulk"],
        ] {
            let m = refusal(Platform::Linux, args).unwrap();
            assert_eq!(
                m, "--metadata-backend is not available on Linux",
                "{args:?}"
            );
        }
        for args in [
            &["--cross-devices"][..],
            &["--home", "--cross-devices"],
            &["scan", "/x", "--cross-devices"],
            &["explore", "/x", "--cross-devices"],
            &["files", "/x", "--cross-devices"],
            &["artifacts", "/x", "--cross-devices"],
            &["plan", "/x", "--cross-devices"],
        ] {
            let m = refusal(Platform::Linux, args).unwrap();
            assert!(
                m.starts_with("--cross-devices is not available on Linux:"),
                "{args:?}: {m}"
            );
        }
    }

    #[test]
    fn linux_offers_every_route_without_darwin_only_flags() {
        for args in [
            &["version"][..],
            &[],
            &["--json"],
            &["--probe"],
            &["--home"],
            &["scan", "--home", "--json"],
            &["explore", "--home", "--no-theme"],
            &["scan"],
            &["scan", "--json", "--probe"],
            &["scan", "/x", "/y"],
            &["scan", "/x", "--probe", "--no-probe"],
            &["files"],
            &["files", "/x", "/y"],
            &["files", "--probe"],
            &["targets"],
            &["targets", "--json", "--probe"],
            &["artifacts"],
            &["artifacts", "/x", "--ecosystem", "linux", "--probe"],
            &["plan"],
            &["plan", "/x", "--json"],
            &["disk"],
            &["disk", "/x", "--json"],
            &["explore"],
            &["explore", "/x", "--probe", "--no-theme"],
            &["--no-theme"],
        ] {
            assert_eq!(refusal(Platform::Linux, args), None, "{args:?}");
        }
    }

    #[test]
    fn help_describes_the_platform() {
        let help = |platform, args: &[&str]| {
            let e = command(platform)
                .try_get_matches_from(std::iter::once("sweep").chain(args.iter().copied()))
                .unwrap_err();
            e.render().to_string()
        };
        let darwin = help(Platform::Darwin, &["--help"]);
        assert!(darwin.contains("where storage goes on macOS"), "{darwin}");
        assert!(darwin.contains("--cross-devices"), "{darwin}");

        let linux = help(Platform::Linux, &["--help"]);
        assert!(!linux.contains("macOS"), "{linux}");
        assert!(!linux.contains("--cross-devices"), "{linux}");
        assert!(linux.contains("--probe"), "{linux}");
        for name in [
            "scan",
            "files",
            "artifacts",
            "plan",
            "targets",
            "disk",
            "version",
            "explore",
        ] {
            assert!(linux.contains(&format!("  {name} ")), "{name}: {linux}");
            assert!(darwin.contains(&format!("  {name} ")), "{name}: {darwin}");
        }
        assert!(linux.contains("sweep --no-theme"), "{linux}");

        for platform in [Platform::Darwin, Platform::Linux] {
            for (args, example) in [
                (&["--help"][..], "  sweep --home\n"),
                (&["scan", "--help"], "  sweep scan --home\n"),
                (&["explore", "--help"], "  sweep explore --home\n"),
            ] {
                let text = help(platform, args);
                assert!(text.contains(example), "{platform:?} {args:?}: {text}");
                assert!(text.contains("      --home"), "{platform:?} {args:?}");
            }

            for name in ["files", "artifacts", "plan", "targets", "disk"] {
                assert!(!help(platform, &[name, "--help"]).contains("--home"));
            }
        }

        let explore = help(Platform::Linux, &["explore", "--help"]);
        assert!(explore.contains("writable local ext4"), "{explore}");
        assert!(!explore.contains("nothing is deleted") && !explore.contains("--cross-devices"));
        let mac_explore = help(Platform::Darwin, &["explore", "--help"]);

        for keys in [explore, mac_explore] {
            for action in [
                "O changes scan scope",
                "f sets filters",
                "s sorts",
                "I focuses Details",
                "W reviews marked entries",
            ] {
                assert!(keys.contains(action), "{action}: {keys}");
            }
        }

        let scan = help(Platform::Linux, &["scan", "--help"]);
        assert!(scan.contains("sweep scan ~/.cache --depth 3"), "{scan}");
        assert!(!scan.contains("Library"), "{scan}");
        assert!(!scan.contains("--cross-devices"), "{scan}");

        let artifacts = help(Platform::Linux, &["artifacts", "--help"]);
        assert!(!artifacts.contains("--cross-devices"), "{artifacts}");
        let listed = |text: &str| {
            let at = text.find("Ecosystems: ").unwrap() + "Ecosystems: ".len();
            let end = at + text[at..].find('.').unwrap();
            text[at..end]
                .split(',')
                .map(|s| s.trim().to_owned())
                .collect::<Vec<_>>()
        };
        let names = |p| {
            crate::classify::Ecosystem::offered(p)
                .iter()
                .map(|e| e.as_str().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(listed(&artifacts), names(Platform::Linux), "{artifacts}");
        let mac_artifacts = help(Platform::Darwin, &["artifacts", "--help"]);
        assert_eq!(
            listed(&mac_artifacts),
            names(Platform::Darwin),
            "{mac_artifacts}"
        );
        let plan = help(Platform::Linux, &["plan", "--help"]);
        assert!(
            plan.contains("live qualification and removal are not available"),
            "{plan}"
        );
        let mac_plan = help(Platform::Darwin, &["plan", "--help"]);
        assert!(
            mac_plan.contains("Review still requires live qualification."),
            "{mac_plan}"
        );
        let disk = help(Platform::Linux, &["disk", "--help"]);
        assert!(disk.contains("/run/media/$USER"), "{disk}");
        assert!(
            disk.contains("user and group\nquotas are not reflected"),
            "{disk}"
        );
        assert!(!disk.contains("macOS"), "{disk}");
        let mac_disk = help(Platform::Darwin, &["disk", "--help"]);
        assert!(mac_disk.contains("external local volumes"), "{mac_disk}");
    }
}
