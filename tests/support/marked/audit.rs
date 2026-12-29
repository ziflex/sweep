//! A failed observation must not prevent the next independent postcheck.
//! Only fixed check names, booleans and exit codes leave the supervisor.
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::os::unix::process::ExitStatusExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::ExitStatus;

#[derive(Default)]
pub struct Audit {
    checks: BTreeMap<&'static str, Option<bool>>,
    failures: Vec<&'static str>,
    launcher_exit: Option<i32>,
    child_exit: Option<i32>,
}

impl Audit {
    pub fn check<T>(&mut self, name: &'static str, f: impl FnOnce() -> T) -> Option<T> {
        let result = attempt(f);
        self.record(name, Some(result.is_some()));
        result
    }

    pub fn record(&mut self, name: &'static str, outcome: Option<bool>) {
        self.checks.insert(name, outcome);

        if outcome != Some(true) {
            self.failures.push(name);
        }
    }

    pub fn launcher(&mut self, status: Option<ExitStatus>, log: &str) -> Option<Value> {
        self.launcher_exit = status.map(|s| s.code().unwrap_or_else(|| -s.signal().unwrap()));
        self.record("launcher", status.map(|s| s.success()));

        if self.launcher_exit != Some(0) {
            let stage = log.lines().rev().find(|s| s.starts_with("STAGE "));

            let failed = match stage {
                Some("STAGE grant") => "grant proof",
                Some("STAGE fixture") => "fixture creation",
                Some("STAGE sweep") => "explorer",
                Some("STAGE rm") => "reference",
                _ => "launcher setup",
            };

            self.record(failed, Some(false));
            self.child_exit = log
                .lines()
                .find_map(|s| s.strip_prefix("EXIT ")?.parse().ok());
            return None;
        }

        let usage = self.check("child record", || {
            let mut rows = log.lines().filter_map(|s| s.strip_prefix("PERF6A "));
            let value = serde_json::from_str(rows.next().unwrap()).unwrap();
            assert!(rows.next().is_none());
            value
        })?;
        self.child_exit = Some(0);
        Some(usage)
    }

    pub fn failure(&self) -> Option<Value> {
        (!self.failures.is_empty()).then(|| {
            json!({
                "failure":self.failures.join(", "), "checks":self.checks,
                "launcher_exit":self.launcher_exit, "child_exit":self.child_exit,
            })
        })
    }
}

pub fn attempt<T>(f: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(f)).ok()
}
