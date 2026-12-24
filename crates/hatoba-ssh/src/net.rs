use std::future::Future;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::stream::{FuturesUnordered, StreamExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

use crate::error::{SshError, SshErrorKind, classify_io};
use crate::proxy::{self, ProxyConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Dns,
    Tcp,
    Proxy,
    ProxyTunnel,
    Handshake,
    Auth,
    Channel,
}

impl Phase {
    fn describe(self) -> &'static str {
        match self {
            Phase::Dns => "resolving the host name",
            Phase::Tcp => "establishing the TCP connection",
            Phase::Proxy => "connecting to the proxy",
            Phase::ProxyTunnel => "waiting for the proxy to connect to the server",
            Phase::Handshake => "the SSH handshake",
            Phase::Auth => "authentication",
            Phase::Channel => "opening the tunnel channel",
        }
    }

    /// The kind of a timeout in this phase: the proxy itself not answering is told apart from
    /// the server not answering.
    fn timeout_kind(self) -> SshErrorKind {
        match self {
            Phase::Proxy => SshErrorKind::ProxyUnreachable,
            _ => SshErrorKind::Timeout,
        }
    }
}

struct ClockState {
    start: Instant,
    paused_total: Duration,
    paused_since: Option<Instant>,
    pause_depth: u32,
    phase: Phase,
}

/// A deadline that does not tick while the user is being asked something
/// (host key prompt, 2FA code). One clock covers DNS + TCP + handshake + auth
/// of a single hop.
pub(crate) struct ConnectClock {
    state: Mutex<ClockState>,
}

pub(crate) struct PauseGuard {
    clock: Arc<ConnectClock>,
}

impl Drop for PauseGuard {
    fn drop(&mut self) {
        let mut s = self.clock.state.lock().unwrap_or_else(|e| e.into_inner());
        s.pause_depth = s.pause_depth.saturating_sub(1);
        if s.pause_depth == 0
            && let Some(since) = s.paused_since.take()
        {
            s.paused_total += since.elapsed();
        }
    }
}

impl ConnectClock {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(ClockState {
                start: Instant::now(),
                paused_total: Duration::ZERO,
                paused_since: None,
                pause_depth: 0,
                phase: Phase::Dns,
            }),
        })
    }

    pub(crate) fn set_phase(&self, phase: Phase) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).phase = phase;
    }

    pub(crate) fn pause(self: &Arc<Self>) -> PauseGuard {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.pause_depth == 0 {
            s.paused_since = Some(Instant::now());
        }
        s.pause_depth += 1;
        drop(s);
        PauseGuard {
            clock: Arc::clone(self),
        }
    }

    fn snapshot(&self) -> (Duration, bool, Phase) {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut paused = s.paused_total;
        if let Some(since) = s.paused_since {
            paused += since.elapsed();
        }
        (
            s.start.elapsed().saturating_sub(paused),
            s.pause_depth > 0,
            s.phase,
        )
    }

    pub(crate) async fn run<F: Future>(
        &self,
        budget: Duration,
        fut: F,
    ) -> Result<F::Output, SshError> {
        tokio::pin!(fut);
        loop {
            let (elapsed, paused, phase) = self.snapshot();
            let remaining = budget.saturating_sub(elapsed);
            if remaining.is_zero() && !paused {
                return Err(SshError::new(
                    phase.timeout_kind(),
                    format!(
                        "timed out after {} s while {}",
                        budget.as_secs_f32().round() as u64,
                        phase.describe()
                    ),
                ));
            }
            let tick = if paused {
                Duration::from_millis(100)
            } else {
                remaining
            };
            tokio::select! {
                out = &mut fut => return Ok(out),
                () = tokio::time::sleep(tick) => {}
            }
        }
    }
}

pub(crate) async fn resolve(host: &str, port: u16) -> Result<Vec<SocketAddr>, SshError> {
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|e| SshError::new(SshErrorKind::Dns, format!("cannot resolve {host}: {e}")))?
        .collect();
    if addrs.is_empty() {
        return Err(SshError::new(
            SshErrorKind::Dns,
            format!("cannot resolve {host}: no addresses found"),
        ));
    }
    Ok(addrs)
}

fn error_rank(kind: SshErrorKind) -> u8 {
    match kind {
        SshErrorKind::Refused => 3,
        SshErrorKind::Timeout => 2,
        SshErrorKind::Unreachable => 1,
        _ => 0,
    }
}

pub(crate) async fn tcp_connect(
    host: &str,
    port: u16,
    clock: &ConnectClock,
) -> Result<(TcpStream, Duration), SshError> {
    clock.set_phase(Phase::Dns);
    let addrs = resolve(host, port).await?;
    clock.set_phase(Phase::Tcp);
    connect_first(&addrs).await
}

pub async fn dial(
    proxy: Option<&ProxyConfig>,
    host: &str,
    port: u16,
    budget: Duration,
) -> Result<TcpStream, SshError> {
    let clock = ConnectClock::new();
    let work = async {
        match proxy {
            Some(proxy) => proxy::open_tunnel(proxy, host, port, &clock).await,
            None => tcp_connect(host, port, &clock).await,
        }
    };
    clock
        .run(budget, work)
        .await
        .and_then(|dialled| dialled)
        .map(|(stream, _)| stream)
        .map_err(|e| e.at(host, port))
}

/// RFC 8305 §5 Connection Attempt Delay.
const HAPPY_EYEBALLS_DELAY: Duration = Duration::from_millis(250);

/// Every address but the resolver's last is capped, so a black-holed one (typically IPv6) cannot
/// hold the result back until the connect budget runs out. The last one keeps the whole budget for
/// a host that is only slow. These are the limits the sequential loop had, and every attempt now
/// starts no later than it did there, so nothing that connected then fails now.
const ATTEMPT_CAP: Duration = Duration::from_secs(4);

/// Interleaves address families starting with the first address's family (RFC 8305 §4).
fn interleave_addresses(addrs: &[SocketAddr]) -> Vec<SocketAddr> {
    let Some(first) = addrs.first() else {
        return Vec::new();
    };
    let prefer_v6 = first.is_ipv6();
    let mut primary = addrs.iter().copied().filter(|a| a.is_ipv6() == prefer_v6);
    let mut secondary = addrs.iter().copied().filter(|a| a.is_ipv6() != prefer_v6);
    let mut out = Vec::with_capacity(addrs.len());
    loop {
        match (primary.next(), secondary.next()) {
            (Some(a), Some(b)) => {
                out.push(a);
                out.push(b);
            }
            (Some(a), None) => {
                out.push(a);
                out.extend(primary);
                break;
            }
            (None, Some(b)) => {
                out.push(b);
                out.extend(secondary);
                break;
            }
            (None, None) => break,
        }
    }
    out
}

/// Connects using Happy Eyeballs (RFC 8305): address families are interleaved, a new attempt
/// starts 250 ms after the previous one if it has not connected (or immediately if the latest
/// attempt fails), and the first connection wins while remaining attempts are dropped.
pub(crate) async fn connect_first(addrs: &[SocketAddr]) -> Result<(TcpStream, Duration), SshError> {
    let (stream, rtt) = connect_first_with(addrs, HAPPY_EYEBALLS_DELAY, TcpStream::connect).await?;
    if let Err(e) = stream.set_nodelay(true) {
        tracing::debug!("set_nodelay failed: {e}");
    }
    Ok((stream, rtt))
}

async fn connect_first_with<T, F, Fut>(
    addrs: &[SocketAddr],
    delay: Duration,
    mut dial: F,
) -> Result<(T, Duration), SshError>
where
    F: FnMut(SocketAddr) -> Fut,
    Fut: Future<Output = std::io::Result<T>>,
{
    let ordered = interleave_addresses(addrs);
    if ordered.is_empty() {
        return Err(SshError::other("no address to connect to"));
    }

    let uncapped = addrs.last().copied();
    let mut in_flight = FuturesUnordered::new();
    let mut next_idx = 0usize;
    let mut last_started = 0usize;
    let mut best: Option<SshError> = None;
    let mut launch_now = true;

    let delay_timer = tokio::time::sleep(delay);
    tokio::pin!(delay_timer);

    loop {
        if launch_now && next_idx < ordered.len() {
            let idx = next_idx;
            next_idx += 1;
            last_started = idx;
            let addr = ordered[idx];
            let capped = Some(addr) != uncapped;
            let fut = dial(addr);
            in_flight.push(async move {
                let started = Instant::now();
                let res = if capped {
                    tokio::time::timeout(ATTEMPT_CAP, fut)
                        .await
                        .unwrap_or_else(|_| {
                            Err(std::io::Error::new(
                                std::io::ErrorKind::TimedOut,
                                "connect attempt timed out",
                            ))
                        })
                } else {
                    fut.await
                };
                (idx, addr, started.elapsed(), res)
            });
            launch_now = false;
            if next_idx < ordered.len() {
                delay_timer.as_mut().reset(Instant::now() + delay);
            }
        }

        let has_more = next_idx < ordered.len();
        tokio::select! {
            biased;
            completed = in_flight.next() => {
                let Some((idx, addr, rtt, result)) = completed else {
                    if has_more {
                        launch_now = true;
                        continue;
                    }
                    return Err(best.unwrap_or_else(|| SshError::other("no address to connect to")));
                };
                match result {
                    Ok(stream) => return Ok((stream, rtt)),
                    Err(e) => {
                        let kind = classify_io(&e);
                        let err = SshError::new(kind, format!("connect to {addr}: {e}"));
                        if best
                            .as_ref()
                            .is_none_or(|b| error_rank(kind) > error_rank(b.kind))
                        {
                            best = Some(err);
                        }
                        if in_flight.is_empty() && !has_more {
                            return Err(best.unwrap_or_else(|| SshError::other("no address to connect to")));
                        }
                        if has_more && (in_flight.is_empty() || idx == last_started) {
                            launch_now = true;
                        }
                    }
                }
            }
            () = &mut delay_timer, if has_more => {
                launch_now = true;
            }
        }
    }
}

/// Milliseconds rounded up so a sub-millisecond loopback RTT shows as 1.
pub(crate) fn ceil_ms(d: Duration) -> u32 {
    let us = d.as_micros();
    u32::try_from(us.div_ceil(1000)).unwrap_or(u32::MAX).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn clock_times_out_when_not_paused() {
        let clock = ConnectClock::new();
        clock.set_phase(Phase::Handshake);
        let started = std::time::Instant::now();
        let err = clock
            .run(Duration::from_millis(200), std::future::pending::<()>())
            .await
            .unwrap_err();
        assert_eq!(err.kind, SshErrorKind::Timeout);
        assert!(err.message.contains("handshake"), "{err}");
        assert!(started.elapsed() >= Duration::from_millis(190));
    }

    #[tokio::test]
    async fn clock_does_not_tick_while_paused() {
        let clock = ConnectClock::new();
        let pauser = Arc::clone(&clock);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let _guard = pauser.pause();
            tokio::time::sleep(Duration::from_millis(600)).await;
        });
        let out = clock
            .run(Duration::from_millis(300), async {
                tokio::time::sleep(Duration::from_millis(700)).await;
                7
            })
            .await;
        assert_eq!(out.unwrap(), 7);
    }

    #[tokio::test]
    async fn nested_pauses_resume_only_after_the_last_guard() {
        let clock = ConnectClock::new();
        let a = clock.pause();
        let b = clock.pause();
        drop(a);
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(clock.snapshot().1, "still paused by the second guard");
        drop(b);
        assert!(!clock.snapshot().1);
        assert!(
            clock.snapshot().0 < Duration::from_millis(30),
            "paused time is excluded"
        );
    }

    #[test]
    fn millisecond_rounding() {
        assert_eq!(ceil_ms(Duration::from_micros(10)), 1);
        assert_eq!(ceil_ms(Duration::ZERO), 1);
        assert_eq!(ceil_ms(Duration::from_micros(1500)), 2);
        assert_eq!(ceil_ms(Duration::from_millis(40)), 40);
    }

    #[test]
    fn best_connect_error_prefers_refused() {
        assert!(error_rank(SshErrorKind::Refused) > error_rank(SshErrorKind::Timeout));
        assert!(error_rank(SshErrorKind::Timeout) > error_rank(SshErrorKind::Unreachable));
        assert!(error_rank(SshErrorKind::Unreachable) > error_rank(SshErrorKind::Io));
    }

    #[test]
    fn interleave_addresses_alternates_families() {
        let v6_a: SocketAddr = "[2001:db8::1]:22".parse().unwrap();
        let v6_b: SocketAddr = "[2001:db8::2]:22".parse().unwrap();
        let v6_c: SocketAddr = "[2001:db8::3]:22".parse().unwrap();
        let v4_a: SocketAddr = "192.0.2.1:22".parse().unwrap();
        let v4_b: SocketAddr = "192.0.2.2:22".parse().unwrap();

        assert_eq!(
            interleave_addresses(&[v6_a, v6_b, v6_c, v4_a, v4_b]),
            vec![v6_a, v4_a, v6_b, v4_b, v6_c]
        );
        assert_eq!(
            interleave_addresses(&[v4_a, v4_b, v6_a]),
            vec![v4_a, v6_a, v4_b]
        );
        assert_eq!(interleave_addresses(&[v4_a, v4_b]), vec![v4_a, v4_b]);
        assert!(interleave_addresses(&[]).is_empty());
    }

    #[tokio::test]
    async fn stalling_first_address_falls_back_after_stagger_delay() {
        use std::sync::atomic::{AtomicBool, Ordering};

        struct DropFlag(Arc<AtomicBool>);
        impl Drop for DropFlag {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }

        let blackhole: SocketAddr = "[2001:db8::1]:22".parse().unwrap();
        let fast: SocketAddr = "192.0.2.1:22".parse().unwrap();
        let first_dropped = Arc::new(AtomicBool::new(false));
        let first_dropped_clone = Arc::clone(&first_dropped);

        let started = std::time::Instant::now();
        let (winner, rtt) =
            connect_first_with(&[blackhole, fast], HAPPY_EYEBALLS_DELAY, move |addr| {
                let flag = Arc::clone(&first_dropped_clone);
                async move {
                    if addr == blackhole {
                        let _guard = DropFlag(flag);
                        std::future::pending::<std::io::Result<SocketAddr>>().await
                    } else {
                        tokio::time::sleep(Duration::from_millis(15)).await;
                        Ok(addr)
                    }
                }
            })
            .await
            .unwrap();
        let total = started.elapsed();

        assert_eq!(winner, fast);
        assert!(
            total >= Duration::from_millis(230) && total < Duration::from_secs(2),
            "expected ~265ms total, got {total:?}"
        );
        assert!(
            total.saturating_sub(rtt) >= Duration::from_millis(220),
            "rtt ({rtt:?}) should exclude the 250ms stagger delay (total {total:?})"
        );
        assert!(
            first_dropped.load(Ordering::SeqCst),
            "losing in-flight attempt must be cancelled immediately"
        );
    }

    #[tokio::test]
    async fn immediate_failure_starts_next_address_without_waiting() {
        let refused: SocketAddr = "[2001:db8::1]:22".parse().unwrap();
        let fast: SocketAddr = "192.0.2.1:22".parse().unwrap();

        let started = std::time::Instant::now();
        let (winner, _) = connect_first_with(
            &[refused, fast],
            Duration::from_secs(2),
            move |addr| async move {
                if addr == refused {
                    Err(std::io::Error::from(std::io::ErrorKind::ConnectionRefused))
                } else {
                    Ok(addr)
                }
            },
        )
        .await
        .unwrap();

        assert_eq!(winner, fast);
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "should not wait for stagger timer after immediate failure: {:?}",
            started.elapsed()
        );
    }

    #[tokio::test]
    async fn slower_first_address_can_still_win_after_second_starts() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio::sync::Notify;

        struct DropFlag(Arc<AtomicBool>);
        impl Drop for DropFlag {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }

        let slow_live: SocketAddr = "[2001:db8::1]:22".parse().unwrap();
        let blackhole: SocketAddr = "192.0.2.1:22".parse().unwrap();
        let second_started = Arc::new(AtomicBool::new(false));
        let second_started_notify = Arc::new(Notify::new());
        let second_dropped = Arc::new(AtomicBool::new(false));
        let started_clone = Arc::clone(&second_started);
        let notify_clone = Arc::clone(&second_started_notify);
        let dropped_clone = Arc::clone(&second_dropped);

        let (winner, _) = connect_first_with(
            &[slow_live, blackhole],
            Duration::from_millis(50),
            move |addr| {
                let s = Arc::clone(&started_clone);
                let n = Arc::clone(&notify_clone);
                let d = Arc::clone(&dropped_clone);
                async move {
                    if addr == slow_live {
                        n.notified().await;
                        Ok(addr)
                    } else {
                        s.store(true, Ordering::SeqCst);
                        n.notify_one();
                        let _guard = DropFlag(d);
                        std::future::pending::<std::io::Result<SocketAddr>>().await
                    }
                }
            },
        )
        .await
        .unwrap();

        assert_eq!(winner, slow_live);
        assert!(second_started.load(Ordering::SeqCst));
        assert!(second_dropped.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn interleaved_order_reaches_other_family_before_second_same_family() {
        let v6_a: SocketAddr = "[2001:db8::1]:22".parse().unwrap();
        let v6_b: SocketAddr = "[2001:db8::2]:22".parse().unwrap();
        let v4_a: SocketAddr = "192.0.2.1:22".parse().unwrap();
        let attempted = Arc::new(Mutex::new(Vec::new()));
        let attempted_clone = Arc::clone(&attempted);

        let (winner, _) = connect_first_with(
            &[v6_a, v6_b, v4_a],
            Duration::from_millis(50),
            move |addr| {
                let log = Arc::clone(&attempted_clone);
                async move {
                    log.lock().unwrap().push(addr);
                    if addr == v4_a {
                        Ok(addr)
                    } else {
                        std::future::pending::<std::io::Result<SocketAddr>>().await
                    }
                }
            },
        )
        .await
        .unwrap();

        assert_eq!(winner, v4_a);
        assert_eq!(*attempted.lock().unwrap(), vec![v6_a, v4_a]);
    }

    #[tokio::test]
    async fn all_failed_returns_highest_ranked_error() {
        let a: SocketAddr = "[2001:db8::1]:22".parse().unwrap();
        let b: SocketAddr = "192.0.2.1:22".parse().unwrap();
        let c: SocketAddr = "192.0.2.2:22".parse().unwrap();

        let err = connect_first_with(
            &[a, b, c],
            Duration::from_millis(20),
            move |addr| async move {
                let kind = if addr == a {
                    std::io::ErrorKind::NetworkUnreachable
                } else if addr == b {
                    std::io::ErrorKind::ConnectionRefused
                } else {
                    std::io::ErrorKind::PermissionDenied
                };
                Err::<(), _>(std::io::Error::from(kind))
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err.kind, SshErrorKind::Refused);
        assert!(err.message.contains("192.0.2.1:22"), "{err}");

        let empty = connect_first_with(&[], Duration::from_millis(20), |_| async {
            Ok::<(), _>(())
        })
        .await
        .unwrap_err();
        assert_eq!(empty.kind, SshErrorKind::Other);
    }

    #[tokio::test]
    async fn earlier_failure_keeps_latest_stagger_while_latest_failure_advances() {
        use tokio::sync::Notify;

        let a: SocketAddr = "[2001:db8::1]:22".parse().unwrap();
        let b: SocketAddr = "192.0.2.1:22".parse().unwrap();
        let c: SocketAddr = "[2001:db8::2]:22".parse().unwrap();
        let attempted = Arc::new(Mutex::new(Vec::new()));
        let attempted_clone = Arc::clone(&attempted);
        let b_started = Arc::new(Notify::new());
        let a_failed = Arc::new(Notify::new());
        let b_started_clone = Arc::clone(&b_started);
        let a_failed_clone = Arc::clone(&a_failed);

        // `a` fails only after `b` has started; `b` still gets its stagger window before `c`
        // starts.
        let (winner, _) = connect_first_with(&[a, b, c], Duration::from_millis(500), move |addr| {
            let log = Arc::clone(&attempted_clone);
            let b_started = Arc::clone(&b_started_clone);
            let a_failed = Arc::clone(&a_failed_clone);
            async move {
                log.lock().unwrap().push(addr);
                if addr == a {
                    b_started.notified().await;
                    a_failed.notify_one();
                    Err(std::io::Error::from(std::io::ErrorKind::ConnectionRefused))
                } else if addr == b {
                    b_started.notify_one();
                    a_failed.notified().await;
                    // Give `connect_first_with` time to process `a`'s failure (well under 500ms).
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    Ok(addr)
                } else {
                    Ok(addr)
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(winner, b);
        assert_eq!(*attempted.lock().unwrap(), vec![a, b]);

        // When the latest attempt (`b`) fails right away while `a` stalls, `c` starts immediately
        // instead of waiting another stagger interval.
        let b_failed_at = Arc::new(Mutex::new(None::<std::time::Instant>));
        let c_started_at = Arc::new(Mutex::new(None::<std::time::Instant>));
        let b_failed_clone = Arc::clone(&b_failed_at);
        let c_started_clone = Arc::clone(&c_started_at);

        let (winner, _) = connect_first_with(&[a, b, c], Duration::from_millis(250), move |addr| {
            let b_failed = Arc::clone(&b_failed_clone);
            let c_started = Arc::clone(&c_started_clone);
            async move {
                if addr == a {
                    std::future::pending::<std::io::Result<SocketAddr>>().await
                } else if addr == b {
                    *b_failed.lock().unwrap() = Some(std::time::Instant::now());
                    Err(std::io::Error::from(std::io::ErrorKind::ConnectionRefused))
                } else {
                    *c_started.lock().unwrap() = Some(std::time::Instant::now());
                    Ok(addr)
                }
            }
        })
        .await
        .unwrap();
        let gap = c_started_at
            .lock()
            .unwrap()
            .unwrap()
            .saturating_duration_since(b_failed_at.lock().unwrap().unwrap());
        assert_eq!(winner, c);
        assert!(
            gap < Duration::from_millis(100),
            "expected `c` to start immediately after `b` failed, gap was {gap:?}"
        );
    }

    /// A black-holed address as the OS reports it: SYN retransmits until it gives up.
    async fn os_syn_timeout() -> std::io::Result<SocketAddr> {
        tokio::time::sleep(Duration::from_secs(21)).await;
        Err(std::io::Error::from(std::io::ErrorKind::TimedOut))
    }

    #[tokio::test(start_paused = true)]
    async fn capped_blackhole_does_not_hide_a_refused_last_address() {
        let blackhole: SocketAddr = "[2001:db8::1]:22".parse().unwrap();
        let refused: SocketAddr = "192.0.2.1:22".parse().unwrap();

        let started = Instant::now();
        let err = connect_first_with(
            &[blackhole, refused],
            HAPPY_EYEBALLS_DELAY,
            |addr| async move {
                if addr == blackhole {
                    os_syn_timeout().await
                } else {
                    Err(std::io::Error::from(std::io::ErrorKind::ConnectionRefused))
                }
            },
        )
        .await
        .unwrap_err();

        assert_eq!(err.kind, SshErrorKind::Refused);
        assert!(err.message.contains("192.0.2.1:22"), "{err}");
        assert_eq!(started.elapsed(), ATTEMPT_CAP);
    }

    #[tokio::test(start_paused = true)]
    async fn refused_first_address_wins_over_uncapped_blackholed_last() {
        let refused: SocketAddr = "[2001:db8::1]:22".parse().unwrap();
        let blackhole: SocketAddr = "192.0.2.1:22".parse().unwrap();

        let started = Instant::now();
        let err = connect_first_with(
            &[refused, blackhole],
            HAPPY_EYEBALLS_DELAY,
            |addr| async move {
                if addr == refused {
                    Err(std::io::Error::from(std::io::ErrorKind::ConnectionRefused))
                } else {
                    os_syn_timeout().await
                }
            },
        )
        .await
        .unwrap_err();

        assert_eq!(err.kind, SshErrorKind::Refused);
        assert!(err.message.contains("[2001:db8::1]:22"), "{err}");
        // The last attempt is left to the connect budget, so only the OS ends it here.
        assert_eq!(started.elapsed(), Duration::from_secs(21));
    }

    #[tokio::test(start_paused = true)]
    async fn slow_last_address_connects_after_earlier_attempts_are_capped() {
        let blackhole: SocketAddr = "[2001:db8::1]:22".parse().unwrap();
        let slow_live: SocketAddr = "192.0.2.1:22".parse().unwrap();

        let started = Instant::now();
        let (winner, rtt) = connect_first_with(
            &[blackhole, slow_live],
            HAPPY_EYEBALLS_DELAY,
            |addr| async move {
                if addr == blackhole {
                    std::future::pending::<std::io::Result<SocketAddr>>().await
                } else {
                    tokio::time::sleep(Duration::from_secs(6)).await;
                    Ok(addr)
                }
            },
        )
        .await
        .unwrap();

        assert_eq!(winner, slow_live);
        assert_eq!(rtt, Duration::from_secs(6));
        assert_eq!(
            started.elapsed(),
            HAPPY_EYEBALLS_DELAY + Duration::from_secs(6)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn slow_last_resolved_address_keeps_the_budget_when_dialed_second() {
        let blackholes: [SocketAddr; 2] = [
            "[2001:db8::1]:22".parse().unwrap(),
            "[2001:db8::2]:22".parse().unwrap(),
        ];
        let slow_live: SocketAddr = "192.0.2.1:22".parse().unwrap();

        let started = Instant::now();
        let (winner, _) = connect_first_with(
            &[blackholes[0], blackholes[1], slow_live],
            HAPPY_EYEBALLS_DELAY,
            |addr| async move {
                if addr == slow_live {
                    tokio::time::sleep(Duration::from_secs(6)).await;
                    Ok(addr)
                } else {
                    std::future::pending::<std::io::Result<SocketAddr>>().await
                }
            },
        )
        .await
        .unwrap();

        assert_eq!(winner, slow_live);
        assert_eq!(
            started.elapsed(),
            HAPPY_EYEBALLS_DELAY + Duration::from_secs(6)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn blackholes_dialed_after_a_refused_last_address_are_capped() {
        let blackholes: [SocketAddr; 2] = [
            "[2001:db8::1]:22".parse().unwrap(),
            "[2001:db8::2]:22".parse().unwrap(),
        ];
        let refused: SocketAddr = "192.0.2.1:22".parse().unwrap();

        let started = Instant::now();
        let err = connect_first_with(
            &[blackholes[0], blackholes[1], refused],
            HAPPY_EYEBALLS_DELAY,
            |addr| async move {
                if addr == refused {
                    Err(std::io::Error::from(std::io::ErrorKind::ConnectionRefused))
                } else {
                    os_syn_timeout().await
                }
            },
        )
        .await
        .unwrap_err();

        assert_eq!(err.kind, SshErrorKind::Refused);
        // The refusal starts the second black hole at once, and its cap ends the attempt.
        assert_eq!(started.elapsed(), HAPPY_EYEBALLS_DELAY + ATTEMPT_CAP);
    }

    #[tokio::test]
    async fn connect_first_real_tcp_recovers_from_refused_first_address() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let live = listener.local_addr().unwrap();
        let accept = tokio::spawn(async move { listener.accept().await });
        let refused = {
            let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            dead.local_addr().unwrap()
        };

        let (stream, rtt) = connect_first(&[refused, live]).await.unwrap();
        assert_eq!(stream.peer_addr().unwrap(), live);
        assert!(stream.nodelay().unwrap());
        assert!(rtt < Duration::from_secs(1), "{rtt:?}");
        accept.await.unwrap().unwrap();
    }
}
