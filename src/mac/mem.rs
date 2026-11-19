//! RAM and CPU numbers for the `--bench` run on macOS.
//! STUB: phase 5 fills this in. Keep these signatures; they match the Linux `mem` module.

use std::collections::BTreeMap;

/// Name of the memory measure, printed in the bench report.
pub const METRIC: &str = "none (not measured yet)";

/// wisp plus its WebKit processes, grouped by process name: name -> (process count, KiB).
pub fn tree_pss_by_name() -> BTreeMap<String, (u32, u64)> {
    BTreeMap::new()
}

/// Total KiB of the same set of processes.
pub fn tree_pss_kb() -> u64 {
    0
}

/// CPU time used so far by the same set of processes, in hundredths of a second.
pub fn tree_cpu_ticks() -> u64 {
    0
}

/// RAM the system could hand out now without swapping, in KiB. 0 means unknown.
pub fn available_kb() -> u64 {
    0
}
