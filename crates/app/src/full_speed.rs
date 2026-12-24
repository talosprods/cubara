//! Asks the system not to run a measurement on a hybrid processor's slow cores.
//!
//! With its screens off, Windows counts a program without a window as background
//! work and keeps it on the efficiency cores: 2 to 5 times slower, on a machine that
//! is idle and on AC power (2026-12-24, `BENCHMARKS.md` "How to record a run").

/// Refuse the power throttling of this process; whether the system agreed.
#[cfg(windows)]
pub fn ask() -> bool {
    throttling(Some(0)).is_some()
}

/// Nothing to ask elsewhere: it has not been seen there.
#[cfg(not(windows))]
pub fn ask() -> bool {
    true
}

/// Set whether the system may slow this process down for power (1), may not (0),
/// or only look; then what the process has decided itself, and to what. `None` when
/// the system refuses.
#[cfg(windows)]
fn throttling(set: Option<u32>) -> Option<(u32, u32)> {
    use std::ffi::c_void;

    /// `PROCESS_POWER_THROTTLING_STATE`.
    #[repr(C)]
    struct State {
        version: u32,
        control: u32,
        state: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn SetProcessInformation(p: *mut c_void, class: i32, at: *const State, size: u32) -> i32;
        fn GetProcessInformation(p: *mut c_void, class: i32, at: *mut State, size: u32) -> i32;
    }
    /// `ProcessPowerThrottling`.
    const CLASS: i32 = 4;
    /// `PROCESS_POWER_THROTTLING_EXECUTION_SPEED`.
    const SPEED: u32 = 1;
    let size = std::mem::size_of::<State>() as u32;
    let mut now = State {
        version: 1,
        control: 0,
        state: 0,
    };
    // SAFETY: the handle is this process's own and needs no closing; both calls are
    // given a whole `State` that outlives them, and its size.
    unsafe {
        if let Some(state) = set {
            let wanted = State {
                version: 1,
                control: SPEED,
                state,
            };
            if SetProcessInformation(GetCurrentProcess(), CLASS, &wanted, size) == 0 {
                return None;
            }
        }
        (GetProcessInformation(GetCurrentProcess(), CLASS, &mut now, size) != 0)
            .then_some((now.control, now.state))
    }
}

#[cfg(all(test, windows))]
mod tests {
    /// From a process the system may slow down to one it may not.
    #[test]
    fn a_measurement_refuses_the_slow_cores() {
        assert_eq!(super::throttling(Some(1)), Some((1, 1)));
        assert!(super::ask());
        assert_eq!(super::throttling(None), Some((1, 0)));
    }
}
