//! Windows registers a suspend/resume callback so the vault is locked *before* the machine
//! sleeps or hibernates. Every platform also runs a fallback that asks the system how long it has
//! slept. The time between two checks can't tell: on a busy computer the process waits just as long
//! for its turn.

use std::time::Duration;
use tokio::sync::mpsc;

pub fn watch_sleep() -> mpsc::UnboundedReceiver<()> {
    let (tx, rx) = mpsc::unbounded_channel();
    #[cfg(target_os = "windows")]
    windows_impl::register(tx.clone());
    tauri::async_runtime::spawn(sleep_detector(tx));
    rx
}

async fn sleep_detector(tx: mpsc::UnboundedSender<()>) {
    const TICK: Duration = Duration::from_secs(5);
    const MIN_SLEEP: Duration = Duration::from_secs(30);
    let mut last = clocks::time_asleep();
    loop {
        tokio::time::sleep(TICK).await;
        let now = clocks::time_asleep().max(last);
        if now - last > MIN_SLEEP && tx.send(()).is_err() {
            return;
        }
        last = now;
    }
}

/// `time_asleep` is how long the system has slept since it started: the difference between a clock
/// that runs during sleep and one that stops. The one that runs is read first, so a wait between
/// the two reads never looks like sleep.
#[cfg(unix)]
mod clocks {
    use std::time::Duration;

    #[cfg(target_os = "macos")]
    const WITH_SLEEP: libc::clockid_t = libc::CLOCK_MONOTONIC_RAW;
    #[cfg(target_os = "macos")]
    const WITHOUT_SLEEP: libc::clockid_t = libc::CLOCK_UPTIME_RAW;
    #[cfg(not(target_os = "macos"))]
    const WITH_SLEEP: libc::clockid_t = libc::CLOCK_BOOTTIME;
    #[cfg(not(target_os = "macos"))]
    const WITHOUT_SLEEP: libc::clockid_t = libc::CLOCK_MONOTONIC;

    pub fn time_asleep() -> Duration {
        let with_sleep = read(WITH_SLEEP);
        with_sleep.saturating_sub(read(WITHOUT_SLEEP))
    }

    fn read(clock: libc::clockid_t) -> Duration {
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `time` is a valid timespec to write to. A clock the system lacks leaves it at 0.
        unsafe { libc::clock_gettime(clock, &mut time) };
        Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
    }
}

#[cfg(target_os = "windows")]
mod clocks {
    use std::time::Duration;

    use windows::Win32::System::WindowsProgramming::{
        QueryInterruptTime, QueryUnbiasedInterruptTime,
    };

    pub fn time_asleep() -> Duration {
        // SAFETY: no arguments.
        let with_sleep = unsafe { QueryInterruptTime() };
        let mut without_sleep = 0;
        // SAFETY: `without_sleep` is a valid u64 to write to.
        if !unsafe { QueryUnbiasedInterruptTime(&mut without_sleep) }.as_bool() {
            return Duration::ZERO;
        }
        // Both count units of 100 ns.
        Duration::from_nanos(with_sleep.saturating_sub(without_sleep) * 100)
    }
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use tokio::sync::mpsc::UnboundedSender;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Power::{
        DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, PowerRegisterSuspendResumeNotification,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DEVICE_NOTIFY_CALLBACK, PBT_APMSUSPEND};

    static SENDER: OnceLock<UnboundedSender<()>> = OnceLock::new();
    static mut PARAMS: DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(callback),
        Context: std::ptr::null_mut(),
    };

    unsafe extern "system" fn callback(
        _ctx: *const c_void,
        kind: u32,
        _setting: *const c_void,
    ) -> u32 {
        if kind == PBT_APMSUSPEND
            && let Some(tx) = SENDER.get()
        {
            let _ = tx.send(());
        }
        0
    }

    pub fn register(tx: UnboundedSender<()>) {
        if SENDER.set(tx).is_err() {
            return;
        }
        let mut handle: *mut c_void = std::ptr::null_mut();
        // SAFETY: PARAMS lives for the whole process; Windows only reads it. The registration is
        // intentionally never removed (it lasts as long as the app).
        let result = unsafe {
            PowerRegisterSuspendResumeNotification(
                DEVICE_NOTIFY_CALLBACK,
                HANDLE(std::ptr::addr_of_mut!(PARAMS).cast()),
                &mut handle,
            )
        };
        if result.is_err() {
            tracing::warn!("suspend notification registration failed: {result:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::clocks::time_asleep;

    /// The most of many reads: a wait inside a read only makes it smaller.
    fn asleep() -> Duration {
        (0..1000).map(|_| time_asleep()).max().unwrap()
    }

    #[test]
    fn a_process_that_waits_is_not_a_computer_that_slept() {
        const WAIT: Duration = Duration::from_millis(200);
        let before = asleep();
        std::thread::sleep(WAIT);
        assert!(asleep().saturating_sub(before) < WAIT / 2);
    }
}
