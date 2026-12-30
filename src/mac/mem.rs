//! RAM and CPU numbers for the `--bench` run on macOS.

use std::{collections::BTreeMap, mem, ptr, sync::OnceLock};

/// Name of the memory measure, printed in the bench report.
pub const METRIC: &str = "physical footprint (the Memory column of Activity Monitor)";

unsafe extern "C" {
    /// Private libSystem call: the process macOS charges `pid` to, such as the app an XPC
    /// service runs for. Takes and returns a plain pid, so it is safe for any input.
    safe fn responsibility_get_pid_responsible_for_pid(pid: libc::pid_t) -> libc::pid_t;
    /// Declared here because libc marks its copy deprecated in favour of a crate wisp does not use.
    safe fn mach_host_self() -> libc::mach_port_t;
    /// Declared here for the same reason as `mach_host_self`.
    fn mach_timebase_info(info: *mut Timebase) -> libc::c_int;
}

/// `mach_timebase_info_data_t`: mach ticks times `numer / denom` is nanoseconds.
#[repr(C)]
struct Timebase {
    numer: u32,
    denom: u32,
}

/// What deciding whether a process is wisp's needs to know about it.
struct Proc {
    pid: i32,
    name: String,
    /// The process macOS charges this one to.
    responsible: i32,
    /// Microseconds since the epoch.
    started_us: u64,
}

/// wisp, anything macOS charges to wisp, and WebKit services charged to whatever wisp itself is
/// charged to that started no earlier than wisp. WebKit's web, network and GPU processes are XPC
/// services, not children, and when wisp runs from a terminal macOS may charge them to the
/// terminal; the start time keeps out those of an app the same terminal started before wisp.
/// ponytail: a WebKit app started from the same terminal after wisp is counted as wisp's.
fn is_ours(me: &Proc, p: &Proc) -> bool {
    p.pid == me.pid
        || p.responsible == me.pid
        || (p.name.starts_with("com.apple.WebKit")
            && p.responsible == me.responsible
            && p.started_us >= me.started_us)
}

/// Every pid on the system right now.
fn all_pids() -> Vec<i32> {
    // SAFETY: a null buffer only asks how many pids there are.
    let n = unsafe { libc::proc_listallpids(ptr::null_mut(), 0) };
    let Ok(n) = usize::try_from(n) else { return Vec::new() };
    let mut pids = vec![0i32; n + 64]; // room for processes started between the two calls
    let bytes = (pids.len() * mem::size_of::<i32>()) as libc::c_int;
    // SAFETY: the kernel writes at most `bytes` bytes, the size of `pids`.
    let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    pids.truncate(usize::try_from(n).unwrap_or(0));
    pids
}

/// None if the process has ended or will not say.
fn describe(pid: i32) -> Option<Proc> {
    let size = mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: `proc_bsdinfo` is all integers, so zero is a valid value; the kernel writes at
    // most `size` bytes into it.
    let info = unsafe {
        let mut info: libc::proc_bsdinfo = mem::zeroed();
        let got = libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size);
        (got == size).then_some(info)
    }?;
    let mut name = [0u8; 64];
    // SAFETY: the kernel writes at most `name.len()` bytes into `name`.
    let len = unsafe { libc::proc_name(pid, name.as_mut_ptr().cast(), name.len() as u32) };
    let len = usize::try_from(len).ok().filter(|&len| len > 0)?;
    Some(Proc {
        pid,
        name: String::from_utf8_lossy(&name[..len]).into_owned(),
        responsible: responsibility_get_pid_responsible_for_pid(pid),
        started_us: info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec,
    })
}

/// None if the process has ended or belongs to another user.
fn rusage(pid: i32) -> Option<libc::rusage_info_v2> {
    // SAFETY: `rusage_info_v2` is all integers, so zero is a valid value; the V2 flavour makes
    // the kernel write exactly one `rusage_info_v2`.
    unsafe {
        let mut info: libc::rusage_info_v2 = mem::zeroed();
        (libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, (&raw mut info).cast()) == 0).then_some(info)
    }
}

/// Name and resource use of each process that counts as wisp's.
fn ours() -> Vec<(String, libc::rusage_info_v2)> {
    let Some(me) = describe(std::process::id() as i32) else { return Vec::new() };
    all_pids()
        .into_iter()
        .filter_map(describe)
        .filter(|p| is_ours(&me, p))
        .filter_map(|p| Some((p.name, rusage(p.pid)?)))
        .collect()
}

/// wisp plus its WebKit processes, grouped by process name: name -> (process count, KiB).
/// Physical footprint, unlike resident size, leaves out shared library pages and counts
/// compressed memory, so the sum does not count the same page twice.
pub fn tree_pss_by_name() -> BTreeMap<String, (u32, u64)> {
    let mut by_name = BTreeMap::new();
    for (name, usage) in ours() {
        let slot: &mut (u32, u64) = by_name.entry(name).or_default();
        slot.0 += 1;
        slot.1 += usage.ri_phys_footprint / 1024;
    }
    by_name
}

/// Total KiB of the same set of processes.
pub fn tree_pss_kb() -> u64 {
    tree_pss_by_name().values().map(|v| v.1).sum()
}

/// CPU time used so far by the same set of processes, in hundredths of a second.
/// The rusage times are mach ticks (41.67 ns on Apple Silicon), not the nanoseconds the header
/// promises, hence the timebase.
pub fn tree_cpu_ticks() -> u64 {
    let ticks: u64 = ours().iter().map(|(_, u)| u.ri_user_time + u.ri_system_time).sum();
    let mut base = Timebase { numer: 0, denom: 0 };
    // SAFETY: `base` is a valid `mach_timebase_info_data_t` for the call to fill in.
    if unsafe { mach_timebase_info(&raw mut base) } != libc::KERN_SUCCESS || base.denom == 0 {
        return 0;
    }
    let nanos = u128::from(ticks) * u128::from(base.numer) / u128::from(base.denom);
    (nanos / 10_000_000) as u64
}

/// RAM the system could hand out now without swapping, in KiB. 0 means unknown.
/// Free (which already includes speculative pages), inactive and purgeable pages.
pub fn available_kb() -> u64 {
    // Each `mach_host_self` call adds a reference to the host port; take one for the whole run.
    static HOST: OnceLock<libc::mach_port_t> = OnceLock::new();
    let host = *HOST.get_or_init(|| mach_host_self());
    let mut count = libc::HOST_VM_INFO64_COUNT;
    // SAFETY: `vm_statistics64` is all integers, so zero is a valid value; the kernel writes at
    // most `count` integers, its size. `vm_page_size` is set before main and never changes.
    let (stats, page) = unsafe {
        let mut stats: libc::vm_statistics64 = mem::zeroed();
        let ok = libc::host_statistics64(host, libc::HOST_VM_INFO64, (&raw mut stats).cast(), &mut count);
        if ok != libc::KERN_SUCCESS {
            return 0;
        }
        (stats, libc::vm_page_size as u64)
    };
    let pages = u64::from(stats.free_count) + u64::from(stats.inactive_count) + u64::from(stats.purgeable_count);
    pages * page / 1024
}

/// The kernel's memory pressure level: 1 normal, 2 warning, 4 critical. None if it cannot be read.
fn pressure_level() -> Option<libc::c_int> {
    let mut level: libc::c_int = 0;
    let mut size = mem::size_of_val(&level);
    let name = c"kern.memorystatus_vm_pressure_level";
    // SAFETY: `name` is NUL-terminated, `level` has room for `size` bytes, and the null new value
    // makes this a read.
    let failed = unsafe { libc::sysctlbyname(name.as_ptr(), (&raw mut level).cast(), &mut size, ptr::null_mut(), 0) };
    (failed == 0).then_some(level)
}

/// Whether macOS says memory is short (warning or worse). `available_kb` does not show this: the
/// system keeps it up by compressing and swapping. On a 48 GB Mac filling with heavy profiles the
/// level turned to warning about 5 s before swap began to grow, with 10 GB still "available".
pub fn under_pressure() -> bool {
    pressure_level().is_some_and(|level| level >= 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TERMINAL: i32 = 50;
    const WISP: i32 = 100;

    fn proc(pid: i32, name: &str, responsible: i32, started_us: u64) -> Proc {
        Proc { pid, name: name.to_string(), responsible, started_us }
    }

    /// wisp started from a terminal at t=1000, so macOS charges wisp to the terminal.
    fn from_terminal() -> Proc {
        proc(WISP, "wisp", TERMINAL, 1000)
    }

    #[test]
    fn counts_wisp_and_what_is_charged_to_it() {
        let me = from_terminal();
        assert!(is_ours(&me, &me));
        assert!(is_ours(&me, &proc(101, "com.apple.WebKit.Networking", WISP, 1500)));
        assert!(is_ours(&me, &proc(102, "helper", WISP, 1500)));
    }

    #[test]
    fn counts_webkit_charged_to_the_same_terminal_after_wisp_started() {
        let me = from_terminal();
        assert!(is_ours(&me, &proc(103, "com.apple.WebKit.WebContent", TERMINAL, 1000)));
        assert!(is_ours(&me, &proc(104, "com.apple.WebKit.GPU", TERMINAL, 2000)));
    }

    #[test]
    fn skips_other_apps_and_their_webkit() {
        let me = from_terminal();
        let safari = 200;
        assert!(!is_ours(&me, &proc(safari, "Safari", safari, 2000)));
        assert!(!is_ours(&me, &proc(201, "com.apple.WebKit.WebContent", safari, 2000)));
        assert!(!is_ours(&me, &proc(TERMINAL, "Terminal", TERMINAL, 10)));
        assert!(!is_ours(&me, &proc(105, "zsh", TERMINAL, 2000)), "only WebKit borrows the terminal");
        assert!(!is_ours(&me, &proc(106, "com.apple.WebKit.WebContent", TERMINAL, 999)), "started before wisp");
    }

    #[test]
    fn launched_from_finder_wisp_is_its_own_responsible_process() {
        let me = proc(WISP, "wisp", WISP, 1000);
        assert!(is_ours(&me, &proc(101, "com.apple.WebKit.WebContent", WISP, 1500)));
        assert!(!is_ours(&me, &proc(201, "com.apple.WebKit.WebContent", 200, 1500)));
    }

    #[test]
    fn own_footprint_is_measured() {
        assert!(tree_pss_kb() > 0);
        let me = describe(std::process::id() as i32).expect("own process");
        assert!(tree_pss_by_name().contains_key(&me.name));
    }

    #[test]
    fn free_ram_is_measured() {
        assert!(available_kb() > 0);
    }

    #[test]
    fn pressure_level_is_read() {
        assert!(matches!(pressure_level(), Some(1 | 2 | 4)), "{:?}", pressure_level());
    }

    #[test]
    fn cpu_ticks_grow_while_busy() {
        let before = tree_cpu_ticks();
        let start = std::time::Instant::now();
        let mut x = 0u64;
        while start.elapsed() < std::time::Duration::from_millis(200) {
            x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(7));
        }
        assert!(tree_cpu_ticks() > before);
    }
}
