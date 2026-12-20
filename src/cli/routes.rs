//! What each platform offers: the parser is the same everywhere, but help
//! describes the running platform and routes it does not offer are refused
//! before any dependency (provider, discovery, terminal) is used.

use super::{Cli, Cmd, Res, ScanInput, Traversal, usage};
use crate::platform::Platform;
use clap::CommandFactory;

const LINUX_ABOUT: &str = "Storage analysis for developer machines (read-only on Linux)";

const LINUX_LONG_ABOUT: &str =
    "sweep measures where storage goes. Reports are read-only; on Linux nothing is ever deleted.

On Linux this release reports on directories you name with
'sweep scan PATH...' and lists the largest files with 'sweep files [PATH...]'
(default: your home directory). Default targets, the explorer and the other
reports are not available on Linux yet.";

const LINUX_EXAMPLES: &str = "Examples:
  sweep scan ~/.cache
  sweep scan ~/src --depth 2 --json
  sweep files ~ --min-size 500MB";

const LINUX_SCAN_EXAMPLES: &str = "Examples:
  sweep scan ~/src ~/.cache
  sweep scan ~/.cache --depth 3 --top 30
  sweep scan ~/src --min-size 100MB --json";

/// Subcommands Linux does not offer yet; hidden from help and refused.
const LINUX_PENDING: &[&str] = &["explore", "artifacts", "plan", "targets", "disk"];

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
            "cross_devices" | "probe" => a.hide(true),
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

/// Refuses, as a usage error, what `platform` does not offer.
pub(super) fn gate(platform: Platform, cli: &Cli) -> Res {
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
        Platform::Linux => linux_pending(cli, &flags),
    }
}

/// Routes this release does not wire on Linux yet.
fn linux_pending(cli: &Cli, flags: &Flags<'_>) -> Res {
    const DEFAULTS: &str = "default targets are not available on Linux yet; name directories with 'sweep scan PATH...'";
    let name = match &cli.cmd {
        None => return Err(usage(DEFAULTS)),
        Some(Cmd::Scan { paths, .. }) if paths.is_empty() => return Err(usage(DEFAULTS)),
        Some(Cmd::Scan { .. } | Cmd::Files { .. } | Cmd::Version) => None,
        Some(Cmd::Explore { .. }) => Some("explore"),
        Some(Cmd::Artifacts { .. }) => Some("artifacts"),
        Some(Cmd::Plan { .. }) => Some("plan"),
        Some(Cmd::Targets { .. }) => Some("targets"),
        Some(Cmd::Disk { .. }) => Some("disk"),
    };
    if let Some(name) = name {
        return Err(usage(format!(
            "'{name}' is not available on Linux yet; use 'sweep scan PATH...' for a report"
        )));
    }
    if flags.probe {
        return Err(usage(
            "--probe is not available on Linux yet: it only applies to default targets",
        ));
    }
    Ok(())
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
    fn linux_offers_version_files_and_scan_of_named_paths() {
        assert_eq!(refusal(Platform::Linux, &["version"]), None);
        assert_eq!(refusal(Platform::Linux, &["scan", "/x", "/y"]), None);
        for args in [
            &["files"][..],
            &["files", "/x", "/y"],
            &["files", "--probe"],
        ] {
            assert_eq!(refusal(Platform::Linux, args), None, "{args:?}");
        }
        assert_eq!(
            refusal(Platform::Linux, &["scan", "/x", "--probe", "--no-probe"]),
            None
        );
        for args in [&[][..], &["--json"], &["scan"], &["scan", "--json"]] {
            let m = refusal(Platform::Linux, args).unwrap();
            assert!(m.starts_with("default targets are not available"), "{m}");
        }
        for name in LINUX_PENDING {
            let m = refusal(Platform::Linux, &[name]).unwrap();
            assert_eq!(
                m,
                format!(
                    "'{name}' is not available on Linux yet; use 'sweep scan PATH...' for a report"
                )
            );
        }
        let m = refusal(Platform::Linux, &["scan", "/x", "--probe"]).unwrap();
        assert!(
            m.starts_with("--probe is not available on Linux yet"),
            "{m}"
        );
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
        assert!(!linux.contains("--probe"), "{linux}");
        assert!(linux.contains("  scan "), "{linux}");
        assert!(linux.contains("  files "), "{linux}");
        assert!(linux.contains("  version "), "{linux}");
        for name in LINUX_PENDING {
            assert!(!linux.contains(&format!("  {name} ")), "{name}: {linux}");
        }
        let scan = help(Platform::Linux, &["scan", "--help"]);
        assert!(scan.contains("sweep scan ~/.cache --depth 3"), "{scan}");
        assert!(!scan.contains("Library"), "{scan}");
        assert!(!scan.contains("--cross-devices"), "{scan}");
    }
}
