//! The prototype's text for a person, and the paths it prints for a program.

use super::{Disk, Disks, passes, scope, table};
use crate::home::Unknown;
use crate::pass::Pass;
use crate::plan::Planned;
use crate::text;
use std::path::PathBuf;

const MOUNTS: &str = "\
22 1 8:1 / / rw - ext4 /dev/sda1 rw
23 22 8:2 / /data rw - ext4 /dev/sda2 rw
24 22 0:21 / /proc rw - proc proc rw
25 22 8:17 / /media/usb rw - exfat /dev/sdb1 rw
26 22 0:40 / /srv/nfs rw - nfs4 server:/export rw
";

fn planned(home: Result<PathBuf, Unknown>) -> Planned {
    let external = Disks(&[("/dev/sdb1", Disk::External)]);

    Planned {
        plan: scope::linux(&table(MOUNTS), &external, home.as_deref().ok()),
        home,
    }
}

pub fn written(write: impl FnOnce(&mut Vec<u8>) -> std::io::Result<()>) -> String {
    let mut out = Vec::new();
    write(&mut out).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn preview_lists_every_filesystem_with_its_reason() {
    let text = written(|out| text::preview(out, &planned(Err(Unknown::Unset))));
    let (list, access) = text.split_once("hold no disk storage\n").unwrap();
    assert_eq!(
        list,
        "\
Full local scan (prototype, read-only)

Scans
  /  ext4, /dev/sda1
  /data  ext4, /dev/sda2
  The home filesystem is not known: HOME is not set. It gets no exception from the rules.

Leaves out
  /media/usb  exfat, external or removable. Name its path to scan it
  /srv/nfs  nfs4, network or host-shared
  1 mounts that "
    );
    assert!(access.ends_with("cannot read count as gaps.\n"));
}

#[test]
fn print0_keeps_warnings_away_from_the_paths() {
    let mut warnings = Vec::new();
    let on_server = planned(Ok("/srv/nfs/u".into()));
    let paths = written(|out| text::print0(out, &mut warnings, &on_server));
    assert_eq!(paths, "/\0/data\0");
    assert_eq!(
        String::from_utf8(warnings).unwrap(),
        "  The home filesystem at /srv/nfs is NOT included.\n"
    );
}

/// The lines about one pass, without the last one, which holds the time.
pub fn report(plan: &scope::Plan, pass: &Pass, number: usize) -> String {
    let text = written(|out| text::results(out, plan, pass, number));
    let (lines, timing) = text.trim_end().rsplit_once('\n').unwrap();
    assert!(timing.contains(" s with "), "{timing}");
    lines.to_owned()
}

#[test]
fn results_name_each_root_and_the_total() {
    let fs = passes::fixture();
    let (plan, passes) = passes::run(&fs, || passes::plan(&fs), true, |_| {});
    let titles = ["Found", "Found again, with the first result still held"];

    for (i, title) in titles.iter().enumerate() {
        assert_eq!(
            report(&plan, &passes[i], i + 1),
            format!(
                "
{title}
  /  4.1 KB, 2 entries, 0 unreadable, 1 skipped
  /data  8.2 KB, 1 entries, 0 unreadable, 0 skipped
  Total unique 12.3 KB, 3 entries, complete for these roots"
            )
        );
    }
}
