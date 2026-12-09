//! The low-memory signal of the whole process. Linux reports the numbers in
//! `/proc/meminfo`, macOS in `host_statistics64` and `sysctl`; the watcher compares both
//! the available physical memory and the commit room against the thresholds of the
//! settings. On Linux the commit room counts only under strict overcommit: the heuristic
//! modes let programs reserve far more virtual memory than the commit limit while plenty
//! of physical memory remains.

use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use tokio::sync::watch;

/// How often the free memory is looked at while the process runs.
const POLL: Duration = Duration::from_secs(2);

/// How long memory must stay low before a server stops for it. A reading that clears in
/// less time, as on a host that gives memory to its guest on demand, stops nothing.
pub const LOW_MEMORY_HOLD: Duration = Duration::from_secs(30);

/// Memory must free beyond this share of the threshold before a low state clears. A
/// machine that hovers at the threshold does not stop and start its servers in a loop.
const HYSTERESIS: f64 = 1.25;

/// When memory counts as low: below both the share of the total and the absolute floor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MemoryThresholds {
    /// Percent of the total memory, for example 5.
    pub low_percent: f32,
    /// The most free memory that still counts as low, for example 1 GiB.
    pub low_bytes: u64,
}

impl Default for MemoryThresholds {
    fn default() -> Self {
        Self {
            low_percent: 5.,
            low_bytes: 1024 * 1024 * 1024,
        }
    }
}

impl MemoryThresholds {
    /// Clamps what the settings file may hold, so a broken value cannot stop everything.
    pub fn new(low_percent: f32, low_megabytes: u32) -> Self {
        let low_percent = if low_percent.is_finite() {
            low_percent.clamp(0., 100.)
        } else {
            Self::default().low_percent
        };
        Self {
            low_percent,
            low_bytes: u64::from(low_megabytes).saturating_mul(1024 * 1024),
        }
    }
}

/// What the system reports about the memory of the machine at one moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryState {
    /// Physical memory that programs can still ask for.
    pub available_physical: u64,
    pub total_physical: u64,
    /// Commit room that is not used yet. Linux counts the swap area in the limit.
    pub available_commit: u64,
    pub commit_limit: u64,
}

impl MemoryState {
    /// Low only when both the available memory and the commit room are nearly gone. A
    /// large machine with a busy commit charge but free physical memory keeps its servers.
    pub fn is_low(&self, thresholds: MemoryThresholds) -> bool {
        self.low_state(thresholds, false)
    }

    /// The state after a reading, with hysteresis on the way up: a low state clears only
    /// above [`HYSTERESIS`] times the thresholds, so a machine at the edge stays stable.
    pub fn low_state(&self, thresholds: MemoryThresholds, was_low: bool) -> bool {
        let available = self.available_physical.min(self.available_commit);
        let total = self.total_physical.min(self.commit_limit);
        if total == 0 {
            return false;
        }
        let margin = if was_low { HYSTERESIS } else { 1.0 };
        let floor = thresholds.low_bytes as f64 * margin;
        let share = f64::from(thresholds.low_percent) * margin;
        (available as f64) < floor && (available as f64) * 100.0 < (total as f64) * share
    }

    /// Whether the commit room is the tighter side: the swap area runs out before the
    /// physical memory does.
    pub fn commit_is_tighter(&self) -> bool {
        self.available_commit < self.available_physical
    }

    /// The numbers the system reports now, or `None` when it cannot answer.
    pub fn now() -> Option<Self> {
        state()
    }
}

/// Total physical memory of the machine, or 0 when the system cannot answer.
pub fn physical_memory() -> u64 {
    state().map_or(0, |state| state.total_physical)
}

/// Reads the current numbers, or `None` when the memory of the machine cannot be read.
#[cfg(target_os = "linux")]
fn state() -> Option<MemoryState> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let state = parse_meminfo(&text)?;
    // A mode that cannot be read leaves the physical numbers in charge, like the heuristic
    // mode the kernel uses when nothing sets it.
    let strict = std::fs::read_to_string("/proc/sys/vm/overcommit_memory")
        .is_ok_and(|mode| parse_overcommit_mode(&mode));
    Some(apply_overcommit_policy(state, strict))
}

/// Whether `/proc/sys/vm/overcommit_memory` selects the strict mode: `2` refuses a
/// reservation beyond the commit limit, while `0` and `1` overcommit.
#[cfg(target_os = "linux")]
fn parse_overcommit_mode(text: &str) -> bool {
    text.trim() == "2"
}

/// The commit room decides the low state only under strict overcommit. In the heuristic
/// modes `Committed_AS` counts virtual reservations, so a JVM or a browser makes it exceed
/// `CommitLimit` while physical memory stays free; the physical numbers then stand in for
/// the commit room, both in the low state and in the notice the UI shows.
#[cfg(target_os = "linux")]
fn apply_overcommit_policy(mut state: MemoryState, strict: bool) -> MemoryState {
    if !strict {
        state.available_commit = state.available_physical;
        state.commit_limit = state.total_physical;
    }
    state
}

/// The fields of `/proc/meminfo`, in bytes. A missing commit limit means the kernel does
/// not account it, so the physical numbers alone decide.
#[cfg(target_os = "linux")]
fn parse_meminfo(text: &str) -> Option<MemoryState> {
    let mut total = None;
    let mut available = None;
    let mut commit_limit = None;
    let mut committed = None;
    for line in text.lines() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let mut fields = value.split_whitespace();
        let Some(number) = fields.next().and_then(|number| number.parse::<u64>().ok()) else {
            continue;
        };
        let bytes = match fields.next() {
            Some("kB") => number.saturating_mul(1024),
            Some(_) => continue,
            None => number,
        };
        match name {
            "MemTotal" => total = Some(bytes),
            "MemAvailable" => available = Some(bytes),
            "CommitLimit" => commit_limit = Some(bytes),
            "Committed_AS" => committed = Some(bytes),
            _ => {}
        }
    }
    let total_physical = total?;
    let commit_limit = commit_limit.unwrap_or(total_physical);
    let available_commit = committed.map_or(commit_limit, |used| commit_limit.saturating_sub(used));
    Some(MemoryState {
        available_physical: available.unwrap_or(0),
        total_physical,
        available_commit,
        commit_limit,
    })
}

/// macOS has no `/proc`: the total comes from `hw.memsize`, the free pages from
/// `host_statistics64`, and the swap area from `vm.swapusage`. Inactive and speculative
/// pages count as available, because the kernel reclaims them before it swaps.
#[cfg(target_os = "macos")]
fn state() -> Option<MemoryState> {
    let total_physical = sysctl_u64(c"hw.memsize");
    let mut counters: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
    let mut count = (std::mem::size_of::<libc::vm_statistics64>()
        / std::mem::size_of::<libc::integer_t>())
        as libc::mach_msg_type_number_t;
    // SAFETY: the host port is a plain value and the counters are writable for as many
    // integers as `count` names, which is the size of the structure.
    // `mach_host_self` is deprecated in libc in favour of the mach2 crate; the call is the
    // same and one call does not earn a dependency.
    #[allow(deprecated)]
    let result = unsafe {
        libc::host_statistics64(
            libc::mach_host_self(),
            libc::HOST_VM_INFO64,
            std::ptr::from_mut(&mut counters).cast::<libc::integer_t>(),
            &mut count,
        )
    };
    if result != libc::KERN_SUCCESS {
        return None;
    }
    let total_physical = total_physical?;
    // SAFETY: a plain query of an unchanged system value.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(0) as u64;
    let free_pages = u64::from(counters.free_count)
        + u64::from(counters.inactive_count)
        + u64::from(counters.speculative_count);
    let available_physical = free_pages.saturating_mul(page);
    let (swap_total, swap_free) = swap_usage();
    Some(MemoryState {
        available_physical,
        total_physical,
        available_commit: available_physical.saturating_add(swap_free),
        commit_limit: total_physical.saturating_add(swap_total),
    })
}

/// One `sysctl` value that is a single 64-bit number, such as `hw.memsize`.
#[cfg(target_os = "macos")]
fn sysctl_u64(name: &std::ffi::CStr) -> Option<u64> {
    let mut value = 0u64;
    let mut length = std::mem::size_of::<u64>();
    // SAFETY: the name is zero-terminated and the output is a writable `u64` of the
    // length passed with it.
    let result = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            std::ptr::from_mut(&mut value).cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    (result == 0 && length == std::mem::size_of::<u64>()).then_some(value)
}

/// The size of the swap area and the part of it that is free, in bytes. A machine
/// without swap answers zeros.
#[cfg(target_os = "macos")]
fn swap_usage() -> (u64, u64) {
    let mut usage: libc::xsw_usage = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::xsw_usage>();
    // SAFETY: the name is zero-terminated and the output is a writable structure of the
    // length passed with it.
    let result = unsafe {
        libc::sysctlbyname(
            c"vm.swapusage".as_ptr(),
            std::ptr::from_mut(&mut usage).cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    if result != 0 {
        return (0, 0);
    }
    (usage.xsu_total, usage.xsu_avail)
}

/// The low-memory state of the whole process. One thread watches the numbers; every
/// server subscribes to its latest value.
pub struct MemoryPressure {
    low: watch::Receiver<bool>,
    thresholds: Arc<Mutex<MemoryThresholds>>,
}

impl MemoryPressure {
    /// Starts the watcher on the first call and shares it afterwards.
    pub fn get() -> &'static Self {
        static PRESSURE: OnceLock<MemoryPressure> = OnceLock::new();
        PRESSURE.get_or_init(MemoryPressure::start)
    }

    /// Changes the thresholds of the settings for the whole process.
    pub fn configure(thresholds: MemoryThresholds) {
        let pressure = Self::get();
        *pressure
            .thresholds
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = thresholds;
    }

    /// A subscription that starts with the current state and changes with it.
    pub fn watch(&self) -> watch::Receiver<bool> {
        self.low.clone()
    }

    fn start() -> Self {
        let thresholds = Arc::new(Mutex::new(MemoryThresholds::default()));
        let initial = state()
            .map(|state| state.is_low(MemoryThresholds::default()))
            .unwrap_or(false);
        let (sender, receiver) = watch::channel(initial);
        let watched = thresholds.clone();
        let _ = thread::Builder::new()
            .name("memory-pressure".to_owned())
            .spawn(move || observe(watched, initial, sender));
        Self {
            low: receiver,
            thresholds,
        }
    }
}

/// Looks at the numbers often enough to stop a server before the machine starts paging.
fn observe(thresholds: Arc<Mutex<MemoryThresholds>>, mut low: bool, sender: watch::Sender<bool>) {
    loop {
        thread::sleep(POLL);
        let limits = *thresholds
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let next = state()
            .map(|state| state.low_state(limits, low))
            .unwrap_or(low);
        if next != low {
            low = next;
            // A subscriber that is gone must not end the watcher for the next one.
            let _ = sender.send(low);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MemoryPressure, MemoryState, MemoryThresholds};
    #[cfg(target_os = "linux")]
    use super::{apply_overcommit_policy, parse_meminfo, parse_overcommit_mode};

    #[test]
    fn the_low_memory_hold_is_thirty_seconds() {
        assert_eq!(super::LOW_MEMORY_HOLD, std::time::Duration::from_secs(30));
    }

    fn gigabytes(count: u64) -> u64 {
        count * 1024 * 1024 * 1024
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn meminfo_is_read_in_bytes() {
        let text = "MemTotal:       16384000 kB\n\
                    MemFree:         1000000 kB\n\
                    MemAvailable:    8192000 kB\n\
                    CommitLimit:    32768000 kB\n\
                    Committed_AS:    4096000 kB\n";
        let state = parse_meminfo(text).unwrap();

        assert_eq!(state.total_physical, 16384000 * 1024);
        assert_eq!(state.available_physical, 8192000 * 1024);
        assert_eq!(state.commit_limit, 32768000 * 1024);
        assert_eq!(state.available_commit, (32768000 - 4096000) * 1024);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_the_strict_overcommit_mode_reads_as_strict() {
        assert!(parse_overcommit_mode("2\n"));
        assert!(!parse_overcommit_mode("0\n"));
        assert!(!parse_overcommit_mode("1\n"));
        assert!(!parse_overcommit_mode(""));
        assert!(!parse_overcommit_mode("garbage"));
    }

    /// `Committed_AS` above `CommitLimit` is ordinary with the heuristic overcommit that
    /// Ubuntu uses by default: the 4.5 GiB of free physical memory are not low memory, and
    /// the commit room stands in as the physical one.
    #[cfg(target_os = "linux")]
    #[test]
    fn reservations_beyond_the_commit_limit_are_not_low_memory() {
        let text = "MemTotal:       12264876 kB\n\
                    MemAvailable:    4753480 kB\n\
                    CommitLimit:    16459172 kB\n\
                    Committed_AS:   28521700 kB\n";
        let state = apply_overcommit_policy(parse_meminfo(text).unwrap(), false);

        assert!(!state.is_low(MemoryThresholds::default()));
        assert!(!state.low_state(MemoryThresholds::default(), false));
        assert_eq!(state.available_commit, state.available_physical);
        assert_eq!(
            state.available_physical.min(state.available_commit),
            4753480 * 1024
        );
    }

    /// Under strict overcommit the kernel really refuses reservations beyond the commit
    /// limit, so an exhausted commit room is low memory even with physical memory free.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_commit_limit_binds_under_strict_overcommit() {
        let text = "MemTotal:       12264876 kB\n\
                    MemAvailable:    4753480 kB\n\
                    CommitLimit:    16459172 kB\n\
                    Committed_AS:   28521700 kB\n";
        let state = apply_overcommit_policy(parse_meminfo(text).unwrap(), true);

        assert_eq!(state.available_commit, 0);
        assert!(state.is_low(MemoryThresholds::default()));
        assert!(state.commit_is_tighter());
    }

    /// Little physical memory is low memory in either mode; the overcommit policy only
    /// decides whether the commit room can add a limit.
    #[cfg(target_os = "linux")]
    #[test]
    fn little_physical_memory_is_low_in_every_overcommit_mode() {
        let text = "MemTotal:       12264876 kB\n\
                    MemAvailable:     524288 kB\n\
                    CommitLimit:    16459172 kB\n\
                    Committed_AS:    4096000 kB\n";
        for strict in [false, true] {
            let state = apply_overcommit_policy(parse_meminfo(text).unwrap(), strict);
            assert!(
                state.is_low(MemoryThresholds::default()),
                "strict = {strict}: {state:?}"
            );
        }
    }

    #[test]
    fn every_subscriber_sees_the_same_state() {
        let first = MemoryPressure::get().watch();
        let second = MemoryPressure::get().watch();
        assert_eq!(*first.borrow(), *second.borrow());
    }

    #[test]
    fn memory_is_low_only_when_both_the_share_and_the_floor_are_gone() {
        let thresholds = MemoryThresholds::default();
        let machine = |available: u64| MemoryState {
            available_physical: available,
            total_physical: gigabytes(32),
            available_commit: gigabytes(64),
            commit_limit: gigabytes(128),
        };

        assert!(!machine(gigabytes(1) + gigabytes(2) / 10).is_low(thresholds));
        assert!(machine(gigabytes(1) - gigabytes(2) / 10).is_low(thresholds));
        let commit = MemoryState {
            available_physical: gigabytes(8),
            total_physical: gigabytes(32),
            available_commit: gigabytes(1) / 2,
            commit_limit: gigabytes(16),
        };
        assert!(commit.is_low(thresholds));
        let plenty = MemoryState {
            available_physical: gigabytes(4),
            total_physical: gigabytes(32),
            available_commit: gigabytes(8),
            commit_limit: gigabytes(16),
        };
        assert!(!plenty.is_low(thresholds));
    }

    #[test]
    fn a_low_state_clears_only_above_the_hysteresis_band() {
        let thresholds = MemoryThresholds::new(5., 512);
        let machine = |available: u64| MemoryState {
            available_physical: available,
            total_physical: gigabytes(32),
            available_commit: gigabytes(64),
            commit_limit: gigabytes(128),
        };
        let megabytes = |count: u64| count * 1024 * 1024;

        assert!(machine(megabytes(400)).low_state(thresholds, false));
        assert!(machine(megabytes(600)).low_state(thresholds, true));
        assert!(!machine(megabytes(650)).low_state(thresholds, true));
        assert!(!machine(gigabytes(1) + gigabytes(2) / 10).low_state(thresholds, false));
    }

    /// The numbers of the machine this runs on: a system that cannot answer would leave
    /// every server running with no memory left.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_machine_reports_its_memory() {
        let state = super::state().expect("macOS reports the memory");
        assert!(state.total_physical > gigabytes(1), "{state:?}");
        assert!(state.available_physical > 0, "{state:?}");
        assert!(
            state.available_physical <= state.available_commit,
            "{state:?}"
        );
        assert!(state.commit_limit >= state.total_physical, "{state:?}");
        assert!(state.commit_limit >= state.available_commit, "{state:?}");
    }
}
