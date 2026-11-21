//! Which profiles stay awake. Pure decisions over plain data, no webviews, so they can be tested
//! without a window. `App` in main.rs gathers the data, asks here, and acts on the answer.
//! SKELETON: the pool task fills this in. Keep these names and types.

/// How many profiles may be loading a page at the same time while waking a batch (start-up,
/// "wake"), so a big restore does not freeze the machine.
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
}

/// Profiles to put to sleep now, least recently used first. Never `active`, never pinned.
pub fn to_sleep(awake: &[Awake], active: Option<&str>, limits: &Limits) -> Vec<String> {
    let cap = if limits.max_live == 0 { usize::MAX } else { limits.max_live };
    let mut candidates: Vec<&Awake> = awake.iter().filter(|a| Some(a.name) != active && !a.pinned).collect();
    candidates.sort_by_key(|a| a.used);
    let over = awake.len().saturating_sub(cap);
    candidates.into_iter().take(over).map(|a| a.name.to_string()).collect()
}

/// Order to wake profiles in at start-up: pinned first, then the rest in the order they were
/// awake last time (`last_awake` is most recent first). No duplicates.
pub fn wake_order(last_awake: &[String], pinned: &[String]) -> Vec<String> {
    let mut order: Vec<String> = pinned.to_vec();
    for name in last_awake {
        if !order.contains(name) {
            order.push(name.clone());
        }
    }
    order
}

/// Whether one more profile may be woken now without dropping under the RAM floor.
pub fn can_wake(limits: &Limits, awake_now: usize) -> bool {
    let cap = if limits.max_live == 0 { usize::MAX } else { limits.max_live };
    awake_now < cap
}
