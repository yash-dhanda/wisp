//! Which profiles stay awake. Pure decisions over plain data, no webviews, so they can be tested
//! without a window. `App` in main.rs gathers the data, asks here, and acts on the answer.
//!
//! Two limits apply. The cap (`max_live`) is the user's own bound on how many profiles are awake.
//! The floor (`floor_kb`) is free RAM to keep, so wisp never pushes the Mac into swap: swapping
//! slows every app, the visible profile included, while a sleeping profile costs no RAM, keeps
//! its login and wakes on its last page in a few seconds. macOS holds free RAM up by swapping, so
//! there the floor also goes by the system's own word that memory is short (`pressure`).

use std::collections::HashSet;

/// How many profiles may be loading a page at the same time while waking a batch (start-up,
/// "wake"), so a big restore does not freeze the machine. Each load is a burst of CPU, network
/// and RAM, and free RAM read before the pages finish loading still looks plentiful; a few at a
/// time lets the floor see what they really cost before more are woken.
pub const MAX_LOADING: usize = 3;

/// One awake profile as the pool sees it.
pub struct Awake<'a> {
    pub name: &'a str,
    /// `App::tick` when it was last shown; lowest is least recently used.
    pub used: u64,
    pub pinned: bool,
}

/// What the pool works within.
pub struct Limits {
    /// Most profiles awake at once. 0 means no cap: only the RAM floor limits.
    pub max_live: usize,
    /// Free RAM to keep, in KiB. 0 turns the floor off.
    pub floor_kb: u64,
    /// Free RAM now, in KiB. 0 means unknown (then the floor is ignored).
    pub free_kb: u64,
    /// Average RAM of one awake profile, in KiB. 0 means unknown.
    pub avg_kb: u64,
    /// The system says it is short of memory. macOS only, where `free_kb` does not show it: it
    /// stays up while the Mac compresses and swaps. Part of the floor, so off when `floor_kb` is 0.
    pub pressure: bool,
    /// A profile was slept too recently to see whether that ended the pressure.
    pub eased: bool,
}

/// WebKit on macOS runs at most this many web processes for one app. To stay under it, it ends the
/// process of the page seen longest ago, and reports that to the app as a crash.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const WEBKIT_PROCESS_LIMIT: usize = 400;

/// Whether a web process that ended while `processes` of them were running was ended by WebKit at
/// its limit. "Near" the limit is WebKit's own margin of 8: it ends one to get back under, so
/// fewer than the limit are left by the time wisp hears of it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn at_process_limit(processes: usize) -> bool {
    processes + 8 >= WEBKIT_PROCESS_LIMIT
}

/// Profiles to put to sleep now, least recently used first, since those are the least likely to
/// be wanted next. Never `active`: it is on screen, and sleeping it would blank the window. Never
/// a pinned one: pinning is how the user keeps a profile awake, for sites that log out or flag
/// accounts that are woken and slept often, or that must keep sending notifications.
///
/// Three needs, each a number of profiles:
/// - Cap: enough to get back within `max_live`.
/// - Floor: when free RAM is known and under `floor_kb`, enough to cover the deficit at `avg_kb`
///   each, rounded up. With no average yet, one at a time: dropping a webview does not hand its
///   RAM back at once (free RAM only rises after the web process exits), so the next check sees
///   what that one gave back and decides again, instead of guessing and sleeping too many.
/// - Pressure: one, for the same reason, and none while `eased`. The system does not say how much
///   it is short, and it takes a moment to take its word back.
///
/// The answer is the largest need, not the sum: both come off the same least-recently-used list,
/// so sleeping the largest number meets the others too. When pins and the active profile leave
/// too few candidates it returns what it can and the pool stays over; the user chose those pins.
pub fn to_sleep(awake: &[Awake], active: Option<&str>, limits: &Limits) -> Vec<String> {
    let live = awake.iter().map(|a| a.name).collect::<HashSet<_>>().len();
    let relief = usize::from(under_pressure(limits) && !limits.eased);
    let need = live.saturating_sub(cap(limits)).max(floor_need(limits)).max(relief);
    let mut candidates: Vec<&Awake> = awake.iter().filter(|a| Some(a.name) != active && !a.pinned).collect();
    candidates.sort_by_key(|a| a.used);
    let mut seen = HashSet::new();
    candidates.retain(|a| seen.insert(a.name));
    candidates.into_iter().take(need).map(|a| a.name.to_string()).collect()
}

/// Order to wake profiles in at start-up. Pinned first, since the user marked those as the ones
/// that matter: in the order they were last used, then pinned ones that were not awake last time,
/// in the order given. Then the rest of `last_awake`, which is most recently used first, so when
/// the cap or the floor stops the restore part way, the ones left asleep are the least likely to
/// be wanted. No duplicates.
pub fn wake_order(last_awake: &[String], pinned: &[String]) -> Vec<String> {
    let is_pinned = |name: &String| pinned.contains(name);
    let pinned_awake = last_awake.iter().filter(|n| is_pinned(n));
    let rest = last_awake.iter().filter(|n| !is_pinned(n));
    let mut seen = HashSet::new();
    pinned_awake.chain(pinned).chain(rest).filter(|n| seen.insert(n.as_str())).cloned().collect()
}

/// Whether one more profile may be woken now. For waking wisp does on its own, such as restoring
/// the awake set at start-up: stopping at the cap or the floor beats waking profiles that
/// `to_sleep` would put straight back to sleep.
///
/// The floor check counts the newcomer at `avg_kb`. With no average yet it counts it as free, so
/// only a floor already breached refuses: the average is unknown until profiles are awake, which
/// is exactly when a start-up restore begins, and `to_sleep` corrects any overshoot after the load.
/// Under pressure nothing is woken, whatever free RAM says.
pub fn can_wake(limits: &Limits, awake_now: usize) -> bool {
    if awake_now >= cap(limits) || under_pressure(limits) {
        return false;
    }
    !floor_known(limits) || limits.free_kb.saturating_sub(limits.avg_kb) >= limits.floor_kb
}

/// The cap as a count: `max_live` 0 means no cap.
fn cap(limits: &Limits) -> usize {
    if limits.max_live == 0 { usize::MAX } else { limits.max_live }
}

/// Whether the floor applies: it is on, and free RAM is known. Unknown free RAM (0, as on
/// Windows) must not read as "no RAM at all", which would put everything to sleep.
fn floor_known(limits: &Limits) -> bool {
    limits.floor_kb > 0 && limits.free_kb > 0
}

/// Whether the system's word that memory is short counts: it is part of the floor.
fn under_pressure(limits: &Limits) -> bool {
    limits.floor_kb > 0 && limits.pressure
}

/// Profiles to sleep to bring free RAM back up to the floor; 0 when the floor does not apply or
/// free RAM is at or above it.
fn floor_need(limits: &Limits) -> usize {
    if !floor_known(limits) || limits.free_kb >= limits.floor_kb {
        return 0;
    }
    if limits.avg_kb == 0 {
        return 1;
    }
    let deficit = limits.floor_kb - limits.free_kb;
    usize::try_from(deficit.div_ceil(limits.avg_kb)).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every limit off: no cap, no floor, nothing known. Tests turn on what they need.
    const OFF: Limits = Limits { max_live: 0, floor_kb: 0, free_kb: 0, avg_kb: 0, pressure: false, eased: false };

    /// `"a b c"`: awake profiles listed in order of use, `a` least recently used. A trailing `*`
    /// pins one: `"a* b"`.
    fn awake(names: &str) -> Vec<Awake<'_>> {
        let names = names.split_whitespace().enumerate();
        names.map(|(i, n)| Awake { name: n.trim_end_matches('*'), used: i as u64, pinned: n.ends_with('*') }).collect()
    }

    /// `to_sleep`'s answer joined with spaces, so an expectation reads like the input.
    fn sleep(names: &str, active: Option<&str>, limits: &Limits) -> String {
        to_sleep(&awake(names), active, limits).join(" ")
    }

    fn wake(last_awake: &str, pinned: &str) -> String {
        let list = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        wake_order(&list(last_awake), &list(pinned)).join(" ")
    }

    #[test]
    fn cap_sleeps_least_recently_used_down_to_the_cap() {
        assert_eq!(sleep("a b c d e", None, &Limits { max_live: 3, ..OFF }), "a b");
        assert_eq!(sleep("a b c", None, &Limits { max_live: 3, ..OFF }), "");
        assert_eq!(sleep("a b", None, &Limits { max_live: 3, ..OFF }), "");
    }

    #[test]
    fn order_of_use_decides_not_order_listed() {
        let mut list = awake("a b c d e");
        list.reverse(); // as a HashMap might hand them over
        assert_eq!(to_sleep(&list, None, &Limits { max_live: 2, ..OFF }), ["a", "b", "c"]);
    }

    #[test]
    fn cap_zero_means_no_cap() {
        assert_eq!(sleep("a b c d e f g h", None, &OFF), "");
        assert!(can_wake(&OFF, 10_000));
    }

    #[test]
    fn active_is_never_chosen() {
        assert_eq!(sleep("a b c d", Some("a"), &Limits { max_live: 2, ..OFF }), "b c");
    }

    #[test]
    fn pinned_are_never_chosen() {
        assert_eq!(sleep("a* b c* d e", None, &Limits { max_live: 2, ..OFF }), "b d e");
    }

    #[test]
    fn too_few_candidates_returns_what_it_can() {
        assert_eq!(sleep("a* b c* d", Some("d"), &Limits { max_live: 1, ..OFF }), "b");
        let floor = Limits { floor_kb: 2_000, free_kb: 100, avg_kb: 10, ..OFF };
        assert_eq!(sleep("a b* c", Some("c"), &floor), "a");
    }

    #[test]
    fn everything_pinned_sleeps_nothing() {
        assert_eq!(sleep("a* b* c*", None, &Limits { max_live: 1, ..OFF }), "");
        assert_eq!(sleep("a* b* c", Some("c"), &Limits { max_live: 1, ..OFF }), "");
        assert_eq!(sleep("a* b* c*", None, &Limits { floor_kb: 2_000, free_kb: 500, ..OFF }), "");
    }

    #[test]
    fn floor_with_known_average_covers_the_deficit_rounded_up() {
        // 900 KiB short at 300 each: exactly 3.
        assert_eq!(sleep("a b c d e f", None, &Limits { floor_kb: 2_000, free_kb: 1_100, avg_kb: 300, ..OFF }), "a b c");
        // 1000 KiB short at 300 each: 3.33, so 4.
        assert_eq!(sleep("a b c d e f", None, &Limits { floor_kb: 2_000, free_kb: 1_000, avg_kb: 300, ..OFF }), "a b c d");
        // 1 KiB short still sleeps one.
        assert_eq!(sleep("a b c", None, &Limits { floor_kb: 2_000, free_kb: 1_999, avg_kb: 300, ..OFF }), "a");
    }

    #[test]
    fn floor_with_unknown_average_sleeps_one_at_a_time() {
        assert_eq!(sleep("a b c d", None, &Limits { floor_kb: 2_000, free_kb: 100, ..OFF }), "a");
    }

    #[test]
    fn floor_met_or_off_sleeps_nothing() {
        let floor = |free_kb| Limits { floor_kb: 2_000, free_kb, avg_kb: 300, ..OFF };
        assert_eq!(sleep("a b c", None, &floor(2_000)), "", "exactly at the floor is fine");
        assert_eq!(sleep("a b c", None, &floor(5_000)), "");
        assert_eq!(sleep("a b c", None, &Limits { free_kb: 100, avg_kb: 300, ..OFF }), "", "floor off");
    }

    #[test]
    fn unknown_free_ram_ignores_the_floor_but_not_the_cap() {
        let unknown = Limits { floor_kb: 2_000, free_kb: 0, avg_kb: 300, ..OFF };
        assert_eq!(sleep("a b c", None, &unknown), "");
        assert_eq!(sleep("a b c d", None, &Limits { max_live: 2, ..unknown }), "a b");
    }

    #[test]
    fn cap_and_floor_together_take_the_larger_need() {
        // Cap wants 1, floor wants 3.
        let floor_bigger = Limits { max_live: 4, floor_kb: 2_000, free_kb: 1_100, avg_kb: 300, ..OFF };
        assert_eq!(sleep("a b c d e", None, &floor_bigger), "a b c");
        // Cap wants 3, floor wants 1 (unknown average).
        let cap_bigger = Limits { max_live: 2, floor_kb: 2_000, free_kb: 1_100, avg_kb: 0, ..OFF };
        assert_eq!(sleep("a b c d e", None, &cap_bigger), "a b c");
        // Both skip the active and the pinned.
        assert_eq!(sleep("a* b c d e", Some("b"), &floor_bigger), "c d e");
    }

    #[test]
    fn a_name_listed_twice_counts_and_sleeps_once() {
        let mut list = awake("a b c");
        list.push(Awake { name: "a", used: 9, pinned: false });
        assert_eq!(to_sleep(&list, None, &Limits { max_live: 2, ..OFF }), ["a"]);
        let all = to_sleep(&list, None, &Limits { max_live: 1, floor_kb: 2_000, free_kb: 100, avg_kb: 10, ..OFF });
        assert_eq!(all, ["a", "b", "c"]);
    }

    #[test]
    fn can_wake_stops_at_the_cap() {
        let cap = Limits { max_live: 3, ..OFF };
        assert!(can_wake(&cap, 2));
        assert!(!can_wake(&cap, 3));
        assert!(!can_wake(&cap, 4));
    }

    #[test]
    fn can_wake_counts_the_newcomer_against_the_floor() {
        let floor = |free_kb, avg_kb| Limits { floor_kb: 2_000, free_kb, avg_kb, ..OFF };
        assert!(can_wake(&floor(3_000, 1_000), 0), "lands exactly on the floor");
        assert!(!can_wake(&floor(3_000, 1_001), 0), "would land 1 KiB under");
        assert!(!can_wake(&floor(500, 1_000), 0), "average bigger than free RAM");
        // Unknown average: only a floor already breached refuses.
        assert!(can_wake(&floor(2_000, 0), 0));
        assert!(!can_wake(&floor(1_999, 0), 0));
    }

    #[test]
    fn can_wake_ignores_a_floor_that_is_off_or_unknown() {
        assert!(can_wake(&Limits { free_kb: 1, avg_kb: 1_000, ..OFF }, 0), "floor off");
        assert!(can_wake(&Limits { floor_kb: 2_000, avg_kb: 1_000, ..OFF }, 0), "free RAM unknown");
    }

    #[test]
    fn can_wake_needs_both_cap_and_floor() {
        let plenty = Limits { max_live: 3, floor_kb: 2_000, free_kb: 9_000, avg_kb: 1_000, ..OFF };
        assert!(can_wake(&plenty, 2));
        assert!(!can_wake(&plenty, 3), "RAM to spare, but at the cap");
        assert!(!can_wake(&Limits { free_kb: 2_500, ..plenty }, 0), "under the cap, but the floor");
    }

    /// A floor that free RAM meets many times over, on a system that says it is short of memory.
    const SHORT: Limits = Limits { floor_kb: 2_000, free_kb: 9_000, avg_kb: 300, pressure: true, ..OFF };

    #[test]
    fn pressure_sleeps_one_though_free_ram_looks_fine() {
        assert_eq!(sleep("a b c d", None, &SHORT), "a");
        assert_eq!(sleep("a b c d", None, &Limits { free_kb: 0, ..SHORT }), "a", "free RAM unknown");
    }

    #[test]
    fn pressure_waits_to_see_what_the_last_sleep_gave_back() {
        assert_eq!(sleep("a b c d", None, &Limits { eased: true, ..SHORT }), "");
        // A real shortfall of free RAM does not wait.
        assert_eq!(sleep("a b c d", None, &Limits { eased: true, free_kb: 1_100, ..SHORT }), "a b c");
    }

    #[test]
    fn pressure_adds_nothing_to_a_larger_need() {
        assert_eq!(sleep("a b c d e", None, &Limits { free_kb: 1_100, ..SHORT }), "a b c");
        assert_eq!(sleep("a b c d e", None, &Limits { max_live: 3, ..SHORT }), "a b");
    }

    #[test]
    fn pressure_never_chooses_the_active_or_a_pinned_one() {
        assert_eq!(sleep("a* b c d", Some("b"), &SHORT), "c");
        assert_eq!(sleep("a* b", Some("b"), &SHORT), "");
    }

    #[test]
    fn pressure_stops_waking() {
        assert!(!can_wake(&SHORT, 0));
        assert!(!can_wake(&Limits { eased: true, ..SHORT }, 5), "still short, however recent the sleep");
        assert!(!can_wake(&Limits { free_kb: 0, ..SHORT }, 0), "free RAM unknown");
        assert!(can_wake(&Limits { pressure: false, ..SHORT }, 0));
    }

    #[test]
    fn floor_off_ignores_pressure() {
        let off = Limits { floor_kb: 0, ..SHORT };
        assert_eq!(sleep("a b c d", None, &off), "");
        assert!(can_wake(&off, 0));
    }

    #[test]
    fn an_end_near_webkits_process_limit_is_the_limit() {
        // 399 left running once it ended the 401st.
        assert!(at_process_limit(399));
        assert!(at_process_limit(400));
        assert!(at_process_limit(392), "WebKit's own margin");
        assert!(!at_process_limit(391));
        assert!(!at_process_limit(30));
        assert!(!at_process_limit(0));
    }

    #[test]
    fn wake_order_puts_pinned_first_in_last_used_order() {
        assert_eq!(wake("a b c d", "d b"), "b d a c");
    }

    #[test]
    fn wake_order_adds_pinned_not_awake_last_time_after_the_other_pinned() {
        assert_eq!(wake("a b c", "x b y"), "b x y a c");
    }

    #[test]
    fn wake_order_without_pins_keeps_last_awake() {
        assert_eq!(wake("c a b", ""), "c a b");
        assert_eq!(wake("", "p q"), "p q");
        assert_eq!(wake("", ""), "");
    }

    #[test]
    fn wake_order_has_no_duplicates() {
        assert_eq!(wake("a b a c b", "c x c x"), "c x a b");
    }
}
