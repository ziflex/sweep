//! What each platform offers: the parser is the same everywhere, but help
//! describes the running platform and routes it does not offer are refused
//! before any dependency (provider, discovery, terminal) is used.

use super::{Cli, Cmd, Res, ScanInput, Traversal, usage};
use crate::platform::Platform;
use clap::CommandFactory;

const LINUX_ABOUT: &str = "Storage analysis for developer machines (read-only on Linux)";

const LINUX_LONG_ABOUT: &str =
    "sweep measures where storage goes. Reports are read-only; on Linux nothing is ever deleted.

On Linux, 'sweep' (or 'sweep scan') reports on the default targets (XDG
directories, package managers, toolchains, AI tool data, temporary
directories) and 'sweep targets' lists them. 'sweep scan PATH...' reports on
directories you name, 'sweep files [PATH...]' lists the largest files,
'sweep artifacts [PATH...]' labels what tools and projects keep there and
'sweep plan [PATH...]' describes potential Cargo cleanup units (default:
your home directory) and 'sweep disk' reports volume capacity. The explorer
is not available on Linux yet.";

const LINUX_EXAMPLES: &str = "Examples:
  sweep
  sweep --json
  sweep scan ~/src --depth 2
  sweep files ~ --min-size 500MB
  sweep artifacts ~/src --ecosystem rust,node
  sweep plan ~/src --json
  sweep disk";

const LINUX_SCAN_EXAMPLES: &str = "Examples:
  sweep scan
  sweep scan ~/src ~/.cache
  sweep scan ~/.cache --depth 3 --top 30
  sweep scan --min-size 100MB --json";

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

/// Subcommands Linux does not offer yet; hidden from help and refused.
const LINUX_PENDING: &[&str] = &["explore"];

/// The parser with help for `platform`. macOS keeps the derived text.
pub(super) fn command(platform: Platform) -> clap::Command {
    let cmd = Cli::command();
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
                name if LINUX_PENDING.contains(&name) => s.hide(true),
                _ => s,
            }
        })
}

/// The flags of a route that a platform may not offer.
#[derive(Debug, Default, PartialEq, Eq)]
struct Flags<'x> {
    metadata_backend: Option<&'x str>,
    cross_devices: bool,
    probe: bool,
}

impl<'x> Flags<'x> {
    fn of_input(i: &'x ScanInput, probe: bool) -> Flags<'x> {
        Flags {
            metadata_backend: i.metadata_backend.as_deref(),
            cross_devices: i.cross_devices,
            probe,
        }
    }

    fn of_traversal(t: &'x Traversal) -> Flags<'x> {
        Flags::of_input(&t.input, t.probe.enabled())
    }

    fn of(cli: &'x Cli) -> Flags<'x> {
        match &cli.cmd {
            None => Flags::of_traversal(&cli.scan.common),
            Some(Cmd::Scan { args, .. }) => Flags::of_traversal(&args.common),
            // `files` accepts --probe for compatibility and runs no tool.
            Some(Cmd::Files { common, .. }) => Flags::of_input(&common.input, false),
            Some(Cmd::Artifacts { common, .. }) => Flags::of_traversal(common),
            Some(Cmd::Plan { input, .. }) => Flags::of_input(input, false),
            Some(Cmd::Explore { args, .. }) => Flags {
                metadata_backend: args.metadata_backend.as_deref(),
                cross_devices: args.cross_devices,
                probe: args.probe.enabled(),
            },
            Some(Cmd::Targets { probe, .. }) => Flags {
                probe: probe.enabled(),
                ..Flags::default()
            },
            Some(Cmd::Disk { .. } | Cmd::Version) => Flags::default(),
        }
    }
}

/// Refuses, as a usage error, what `platform` does not offer. `explores`:
/// a bare `sweep` that would open the explorer.
pub(super) fn gate(platform: Platform, cli: &Cli, explores: bool) -> Res {
    let flags = Flags::of(cli);
    if flags.metadata_backend.is_some() && !platform.metadata_backends() {
        return Err(usage(format!(
            "--metadata-backend is not available on {}",
            platform.name()
        )));
    }
    if flags.cross_devices && !platform.cross_devices() {
        return Err(usage(format!(
            "--cross-devices is not available on {}: a scan stays on the filesystem of each path; name a mounted filesystem's path to scan it",
            platform.name()
        )));
    }
    match platform {
        Platform::Darwin => Ok(()),
        Platform::Linux => linux_pending(cli, explores),
    }
}

/// Routes this release does not wire on Linux yet.
fn linux_pending(cli: &Cli, explores: bool) -> Res {
    let name = match &cli.cmd {
        None if explores => Some("explore"),
        None
        | Some(
            Cmd::Scan { .. }
            | Cmd::Files { .. }
            | Cmd::Artifacts { .. }
            | Cmd::Plan { .. }
            | Cmd::Targets { .. }
            | Cmd::Disk { .. }
            | Cmd::Version,
        ) => None,
        Some(Cmd::Explore { .. }) => Some("explore"),
    };
    match name {
        Some(name) => Err(usage(format!(
            "'{name}' is not available on Linux yet; use 'sweep scan' for a report"
        ))),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::Fail;
    use super::*;
    use clap::FromArgMatches;

    fn parse(platform: Platform, args: &[&str]) -> Cli {
        let m = command(platform)
            .try_get_matches_from(std::iter::once("sweep").chain(args.iter().copied()))
            .unwrap();
        Cli::from_arg_matches(&m).unwrap()
    }

    fn refusal(platform: Platform, args: &[&str]) -> Option<String> {
        refusal_of(platform, args, false)
    }

    fn refusal_of(platform: Platform, args: &[&str], explores: bool) -> Option<String> {
        match gate(platform, &parse(platform, args), explores) {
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
    fn linux_offers_reports_on_default_targets_and_named_paths() {
        for args in [
            &["version"][..],
            &[],
            &["--json"],
            &["--probe"],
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
        ] {
            assert_eq!(refusal(Platform::Linux, args), None, "{args:?}");
        }
        let pending = |name: &str| {
            format!("'{name}' is not available on Linux yet; use 'sweep scan' for a report")
        };
        // A bare `sweep` on a terminal would open the explorer.
        assert_eq!(
            refusal_of(Platform::Linux, &[], true),
            Some(pending("explore"))
        );
        assert_eq!(refusal_of(Platform::Darwin, &[], true), None);
        for name in LINUX_PENDING {
            assert_eq!(refusal(Platform::Linux, &[name]), Some(pending(name)));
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
        for name in LINUX_PENDING {
            assert!(darwin.contains(&format!("  {name} ")), "{darwin}");
        }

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
        ] {
            assert!(linux.contains(&format!("  {name} ")), "{name}: {linux}");
        }
        for name in LINUX_PENDING {
            assert!(!linux.contains(&format!("  {name} ")), "{name}: {linux}");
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
