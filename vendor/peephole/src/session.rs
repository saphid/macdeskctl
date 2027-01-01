//! The connection. A background task dials the server when a tool first needs it, runs the
//! handshake, and keeps the local framebuffer current while tools are in use; tools read that
//! cache rather than wait on the network for pixels, except for the first look after our own
//! input (see [`Session::freshen`]) or after an idle pause (see [`Session::ready`]).
//!
//! Per connection, a reader applies each `FramebufferUpdate` atomically and bumps a frame counter,
//! and a writer sends input and keeps one incremental update request outstanding (paced, so a
//! busy screen cannot flood us) until no tool has called for [`Idle::pause`]. After
//! [`Idle::disconnect`] the connection closes until the next tool. A failed connection is retried
//! with backoff, except after an authentication failure: retrying a wrong password could lock the
//! account.

mod transport;
use crate::framebuffer::coverage::Coverage;
use crate::screenshot::{DEFAULT_MAX_EDGE, Region, ScreenSpace};
use transport::Wire;

/// Options for the first observation and the transport used on every connection.
#[derive(Default)]
pub struct StartOptions {
    pub region: Option<Region>,
    pub ssh: Option<String>,
}

use std::{
    convert::Infallible,
    fmt,
    pin::pin,
    sync::{
        Arc, Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::{Context as _, anyhow, bail, ensure};
use tokio::{
    io::{AsyncWriteExt as _, BufReader},
    net::TcpStream,
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
    time::{Instant, sleep_until, timeout, timeout_at},
};
use tracing::{info, warn};

use crate::base::{Res, Void};
use crate::credentials::Credentials;
use crate::framebuffer::{Framebuffer, Rect};
use crate::rfb::handshake::{self as setup, Login, Negotiated};
use crate::rfb::{
    AuthError, ClientMessage, MessageReader, PixelFormat, ServerMessage, Version, handshake,
    proto::{encoding, security},
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
/// At most ten update requests a second: plenty for an agent, and a busy screen (a video) cannot
/// saturate the link.
const MIN_UPDATE_INTERVAL: Duration = Duration::from_millis(100);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// Keepalive probes start after this much silence, so a vanished peer is noticed in about a
/// minute and a half instead of hours.
const KEEPALIVE_IDLE: Duration = Duration::from_secs(30);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(10);
const READ_BUFFER: usize = 256 * 1024;

/// Where to connect, and as whom.
#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub host: String,
    pub port: u16,
    pub credentials: Credentials,
    /// No [`Input`] exists at all, so nothing can send a key or pointer event.
    pub view_only: bool,
    pub idle: Idle,
}

/// What a session does when no tool is using it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Idle {
    /// Stop asking for updates after this long without a tool. A session that kept asking would
    /// pull a playing video, or a screensaver, ten frames a second for as long as it lived.
    pub pause: Duration,
    /// Close the connection after this long without a tool; the next one reconnects.
    pub disconnect: Duration,
}

impl Default for Idle {
    fn default() -> Self {
        Self {
            pause: Duration::from_secs(30),
            disconnect: Duration::from_mins(10),
        }
    }
}

/// What the connected server told us about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Desktop {
    pub name: String,
    pub version: Version,
    /// The server is macOS Screen Sharing.
    pub apple: bool,
    pub security: u8,
}

/// The connection's state, as tools report it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Not connected, because no tool has needed the server lately.
    Idle,
    Connecting,
    /// Authenticated, with a known desktop size. No complete image yet.
    Initialized(Desktop),
    /// Received a complete pixel-bearing update for the initial full request.
    Connected(Desktop),
    Retrying {
        error: String,
        retry_in: Duration,
    },
    /// Stopped for good, usually because the login was refused.
    Failed(String),
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Idle => f.write_str("idle (connects at the next tool call)"),
            Self::Connecting => f.write_str("connecting"),
            Self::Initialized(desktop) | Self::Connected(desktop) => write!(f, "connected to {:?} (RFB {}, {})", desktop.name, desktop.version, security::name(desktop.security)),
            Self::Retrying { error, retry_in } => write!(f, "disconnected ({error}); retrying in {}s", retry_in.as_secs_f32().ceil()),
            Self::Failed(error) => write!(f, "stopped: {error}"),
        }
    }
}

/// What [`Session::wait_for_change`] saw, timed from the start of the wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Nothing changed before the timeout.
    None,
    /// The region changed, and its last change was followed by the full settle period.
    Settled { first: Duration, last: Duration },
    /// The region was still changing when the timeout came.
    Unsettled { first: Duration },
}

/// What tools queue for the writer. One queue keeps a refresh behind the input it follows.
#[derive(Debug)]
enum Outgoing {
    Message(ClientMessage, u64, oneshot::Sender<()>),
    Refresh(Refresh),
}

/// A request for `area` outright. `done` fires once an update that covers it has landed.
#[derive(Debug)]
struct Refresh {
    area: Rect,
    done: oneshot::Sender<()>,
    received: Option<Coverage>,
}

/// Queues `outgoing` for the writer.
async fn queue(tx: &mpsc::Sender<Outgoing>, outgoing: Outgoing) -> Void {
    tx.send(outgoing).await.map_err(|_| anyhow!("the session has stopped"))
}

/// How tools are using the session, so it can stop streaming, and let go of the server, when
/// nobody is.
#[derive(Debug, Clone, Copy, Default)]
struct Activity {
    /// When a tool last arrived or finished: `None` before the first.
    used: Option<Instant>,
    /// Tools that need the update stream until they finish.
    busy: usize,
    /// The writer has stopped asking for updates, so the cache may be behind the screen.
    paused: bool,
}

impl Activity {
    /// Whether no tool has used the session for `period`.
    fn idle_for(&self, period: Duration) -> bool {
        self.busy == 0 && self.used.is_none_or(|used| used.elapsed() >= period)
    }
}

/// Keeps the update stream going while a tool waits on it.
struct Busy<'a>(&'a watch::Sender<Activity>);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|a| {
            a.busy -= 1;
            a.used = Some(Instant::now());
        });
    }
}

/// Sends input to the server. Only a session that is not view-only has one.
#[derive(Debug, Clone)]
pub struct Input {
    generation: Arc<AtomicU64>,
    bound: Option<u64>,
    tx: mpsc::Sender<Outgoing>,
    /// Input messages queued so far.
    sent: Arc<AtomicU64>,
}

impl Input {
    /// Keep all events in a gesture on the same connection.
    pub(crate) fn gesture(&self) -> Self {
        Self {
            bound: Some(self.generation.load(Ordering::Acquire)),
            ..self.clone()
        }
    }

    /// Moves the pointer to framebuffer pixel (`x`, `y`) with `buttons` held.
    ///
    /// # Errors
    ///
    /// When the session task has stopped.
    pub async fn pointer(&self, x: u16, y: u16, buttons: u8) -> Void {
        self.send(ClientMessage::Pointer { x, y, buttons }).await
    }

    /// Presses or releases the key `keysym`.
    ///
    /// # Errors
    ///
    /// When the session task has stopped.
    pub async fn key(&self, keysym: u32, down: bool) -> Void {
        self.send(ClientMessage::Key { keysym, down }).await
    }

    async fn send(&self, message: ClientMessage) -> Void {
        self.sent.fetch_add(1, Ordering::AcqRel);
        let generation = self.bound.unwrap_or_else(|| self.generation.load(Ordering::Acquire));
        let (ack, written) = oneshot::channel();
        queue(&self.tx, Outgoing::Message(message, generation, ack)).await?;
        written.await.context("connection changed during input; delivery may be partial, inspect before retrying")
    }
}

/// A handle on the background connection. Dropping it stops the connection.
pub struct Session {
    coverage: Arc<RwLock<Coverage>>,
    framebuffer: Arc<RwLock<Framebuffer>>,
    frames: watch::Receiver<u64>,
    state: watch::Receiver<State>,
    activity: Arc<watch::Sender<Activity>>,
    /// Refreshes go here; input goes through `input`, on the same queue.
    outgoing: mpsc::Sender<Outgoing>,
    input: Option<Input>,
    /// `Input::sent` as of the last refresh of the whole frame.
    fresh: AtomicU64,
    task: JoinHandle<()>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Session {
    /// Starts connecting in the background.
    #[must_use]
    pub fn spawn(config: SessionConfig) -> Self {
        Self::start(config, None, StartOptions::default())
    }

    /// Request a screen-space crop before loading the remaining desktop.
    #[must_use]
    pub fn spawn_region(config: SessionConfig, region: Region) -> Self {
        Self::start(config, None, StartOptions { region: Some(region), ssh: None })
    }

    /// Overlap a profile lookup with the public, Apple-only greeting and type selection.
    /// Drops the socket on lookup failure. Reconnects use the normal handshake.
    ///
    /// # Errors
    /// Returns a credential provider error, or refusal of Apple account login.
    pub async fn apple_profile(host: String, port: u16, resolve: impl Future<Output = Res<Credentials>>) -> Res<Self> {
        Self::apple_with_options(host, port, resolve, StartOptions::default()).await
    }

    /// Start an Apple session, optionally using a saved SSH alias and prioritizing a crop.
    ///
    /// # Errors
    /// Returns provider, SSH and negotiation failures. SSH never falls back to direct TCP.
    pub async fn apple_with_options(host: String, port: u16, resolve: impl Future<Output = Res<Credentials>>, options: StartOptions) -> Res<Self> {
        if let Some(alias) = &options.ssh {
            ensure!(transport::valid_alias(alias), "SSH needs a saved OpenSSH host alias");
            ensure!(matches!(host.as_str(), "127.0.0.1" | "::1"), "SSH requires remote loopback");
        }
        let prepare = async {
            let mut tcp = Wire::open(&host, port, options.ssh.as_deref()).await?;
            let start = setup::negotiate(&mut tcp.io, Login::APPLE).await?;
            Ok::<_, anyhow::Error>((tcp, start))
        };
        // The provider and network attempt are cancelled together on a terminal error.
        let (credentials, first) = tokio::try_join!(resolve, async {
            match timeout(HANDSHAKE_TIMEOUT, prepare).await {
                Ok(Ok(pair)) => Ok(Some(pair)),
                Ok(Err(e)) if e.is::<AuthError>() => Err(e),
                Ok(Err(e)) if options.ssh.is_some() => Err(e.context("SSH forwarding failed. Check alias, known hosts and Screen Sharing")),
                Err(_) if options.ssh.is_some() => Err(anyhow!("SSH negotiation timed out")),
                _ => Ok(None), // No login attempted. Let the regular connection loop handle transport errors.
            }
        })?;
        ensure!(credentials.username.is_some() && credentials.password.is_some(), "Mac account required");
        Ok(Self::start(
            SessionConfig {
                host,
                port,
                credentials,
                view_only: false,
                idle: Idle::default(),
            },
            first,
            options,
        ))
    }

    fn start(config: SessionConfig, first: Option<(Wire, Negotiated)>, options: StartOptions) -> Self {
        let framebuffer = Arc::new(RwLock::new(Framebuffer::default()));
        let (frames_tx, frames) = watch::channel(0);
        let (state_tx, state) = watch::channel(State::Idle);
        let activity = Arc::new(watch::Sender::new(Activity::default()));
        let (outgoing, outgoing_rx) = mpsc::channel(256);
        let generation = Arc::new(AtomicU64::new(0));
        let input = (!config.view_only).then(|| Input {
            generation: generation.clone(),
            bound: None,
            tx: outgoing.clone(),
            sent: Arc::default(),
        });
        let coverage = Arc::new(RwLock::new(Coverage::default()));
        let shared = Shared {
            options,
            coverage: coverage.clone(),
            generation,
            framebuffer: framebuffer.clone(),
            frames: frames_tx,
            state: state_tx,
            activity: activity.clone(),
            refreshes: Mutex::default(),
        };
        let task = tokio::spawn(run(config, shared, outgoing_rx, first));
        Self {
            coverage,
            framebuffer,
            frames,
            state,
            activity,
            outgoing,
            input,
            fresh: AtomicU64::new(0),
            task,
        }
    }

    #[must_use]
    pub fn state(&self) -> State {
        self.state.borrow().clone()
    }

    /// The input channel, unless the session is view-only.
    #[must_use]
    pub fn input(&self) -> Option<&Input> {
        self.input.as_ref()
    }

    /// The current frame. Hold it briefly: the reader waits for it to paint the next update.
    pub fn framebuffer(&self) -> RwLockReadGuard<'_, Framebuffer> {
        read(&self.framebuffer)
    }

    /// Runs `f` on the current frame on a blocking thread, for work too heavy for the async
    /// runtime (scaling and encoding a screenshot).
    ///
    /// # Errors
    ///
    /// When the blocking task panics.
    pub async fn inspect<R: Send + 'static>(&self, f: impl FnOnce(&Framebuffer) -> R + Send + 'static) -> Res<R> {
        let framebuffer = self.framebuffer.clone();
        tokio::task::spawn_blocking(move || f(&read(&framebuffer))).await.context("the screenshot task failed")
    }

    /// Wait for authenticated desktop metadata without requesting fresh pixels.
    /// Never use this as permission to read pixels or send input.
    ///
    /// # Errors
    /// The session stopped or did not initialize in time.
    pub async fn metadata(&self, wait: Duration) -> Res<Desktop> {
        let _busy = self.busy();
        let mut state = self.state.clone();
        let current = timeout(wait, state.wait_for(|s| matches!(s, State::Initialized(_) | State::Connected(_) | State::Failed(_))))
            .await
            .context("timed out waiting for desktop metadata")?
            .context("session stopped")?;
        match &*current {
            State::Initialized(desktop) | State::Connected(desktop) => Ok(desktop.clone()),
            other => bail!("not connected: {other}"),
        }
    }

    /// Waits up to `wait` for a connection with a current frame, connecting an idle session.
    /// Every tool comes through here first, which is what keeps the session awake.
    ///
    /// While no tool was calling, the writer may have stopped asking for updates and the cache
    /// fallen behind the screen; then the whole frame is fetched outright before this returns.
    ///
    /// # Errors
    ///
    /// When the session has failed for good, or has no current frame after `wait`.
    pub async fn ready(&self, wait: Duration) -> Res<Desktop> {
        let deadline = Instant::now() + wait;
        // A slow first frame is still active work. Otherwise the writer can
        // pause immediately on arrival and consume the deadline on a second frame.
        let _busy = self.busy();
        let mut state = self.state.clone();
        let desktop = match timeout_at(deadline, state.wait_for(|s| matches!(s, State::Connected(_) | State::Failed(_)))).await {
            Ok(Ok(state)) => match &*state {
                State::Connected(desktop) => desktop.clone(),
                other => bail!("not connected: {other}"),
            },
            Ok(Err(_)) => bail!("the session has stopped"),
            Err(_) => bail!("not connected after {}s: {}", wait.as_secs(), self.state()),
        };
        if self.activity.borrow().paused {
            let bounds = self.framebuffer().bounds();
            let caught_up = self.refresh(bounds, deadline.saturating_duration_since(Instant::now())).await?;
            ensure!(caught_up, "the server sent no fresh frame within {}s", wait.as_secs());
        }
        Ok(desktop)
    }

    /// A regional observation can finish before unrelated monitors arrive.
    ///
    /// # Errors
    /// Reject missing pixels, including unoccupied gaps between displays.
    pub async fn ready_for(&self, region: Option<Region>, edge: u32, wait: Duration) -> Res<()> {
        let Some(region) = region else {
            return self.ready(wait).await.map(drop);
        };
        let _busy = self.busy();
        let deadline = Instant::now() + wait;
        let mut frames = self.frames.clone();
        self.metadata(wait).await?;
        loop {
            frames.borrow_and_update();
            let area = {
                let fb = self.framebuffer();
                ScreenSpace::new(fb.width(), fb.height(), edge).to_framebuffer_rect(&region)?
            };
            if matches!(self.state(), State::Connected(_) | State::Initialized(_)) && read(&self.coverage).contains(area) {
                if self.activity.borrow().paused {
                    ensure!(self.refresh(area, deadline.saturating_duration_since(Instant::now())).await?, "no fresh regional pixels");
                }
                return Ok(());
            }
            timeout_at(deadline, frames.changed())
                .await
                .context("requested region did not receive pixels")?
                .context("session stopped")?;
        }
    }

    /// Makes sure `area` of the cache is no older than our last input, waiting up to `wait`.
    ///
    /// The incremental stream can lag well behind the screen: while a menu is open, macOS Screen
    /// Sharing sends a thin band of it about once a second and the rest only once the menu
    /// closes. So when input has gone out since the whole frame was last refreshed, `area` is
    /// requested outright, which the server answers from a fresh capture. Returns false when that
    /// did not land in time, leaving the cached pixels.
    ///
    /// # Errors
    ///
    /// When the session stops.
    pub async fn freshen(&self, area: Rect, wait: Duration) -> Res<bool> {
        if self.stale() { self.refresh(area, wait).await } else { Ok(true) }
    }

    /// Whether input has gone out since the whole frame was last refreshed.
    fn stale(&self) -> bool {
        self.input.as_ref().is_some_and(|input| input.sent.load(Ordering::Acquire) > self.fresh.load(Ordering::Acquire))
    }

    /// Requests `area` outright, after any input already queued, and waits up to `wait` for it.
    async fn refresh(&self, area: Rect, wait: Duration) -> Res<bool> {
        let sent = self.input.as_ref().map_or(0, |input| input.sent.load(Ordering::Acquire));
        let (done, landed) = oneshot::channel();
        queue(&self.outgoing, Outgoing::Refresh(Refresh { area, done, received: None })).await?;
        let landed = matches!(timeout(wait, landed).await, Ok(Ok(())));
        if landed && area == self.framebuffer().bounds() {
            self.fresh.fetch_max(sent, Ordering::AcqRel);
        }
        Ok(landed)
    }

    /// Waits up to `wait` for a pixel in `area` to change, then until `area` has been still for
    /// `settle`, so the caller sees a finished frame rather than the first step of an animation
    /// (a menu bar item highlights before its menu draws). A zero `settle` returns at the first
    /// change.
    ///
    /// After our own input, a quiet spell may only mean the server is holding pixels back (see
    /// [`Self::freshen`]), so each apparent settle is checked against a fresh copy of `area`
    /// before it is reported.
    ///
    /// # Errors
    ///
    /// When `area` lies outside the framebuffer, or the session stops.
    pub async fn wait_for_change(&self, area: Rect, wait: Duration, settle: Duration) -> Res<Change> {
        let _busy = self.busy();
        let start = Instant::now();
        let deadline = start + wait;
        let verify = self.stale() && !settle.is_zero();
        let mut frames = self.frames.clone();
        // Mark the current frame seen before taking the baseline, so no frame slips between.
        frames.borrow_and_update();
        let mut last = self.framebuffer().crop(&area)?;
        // When the region first and most recently changed, and whether a fresh copy has confirmed
        // the latest change is the last.
        let mut changes: Option<(Instant, Instant)> = None;
        let mut verified = false;
        loop {
            let until = changes.map_or(deadline, |(_, latest)| (latest + settle).min(deadline));
            match timeout_at(until, frames.changed()).await {
                Ok(Err(_)) => bail!("the session has stopped"),
                Ok(Ok(())) => {
                    let fb = self.framebuffer();
                    if !fb.matches(&area, &last) {
                        // After a resize the region may not fit; an empty baseline never matches.
                        last = fb.crop(&area).unwrap_or_default();
                        let now = Instant::now();
                        changes = Some(changes.map_or((now, now), |(first, _)| (first, now)));
                        verified = false;
                    }
                }
                Err(_) => {
                    let now = Instant::now();
                    if verify && changes.is_some() && !verified && now < deadline {
                        // The refreshed frame bumps `frames`, so the loop compares it like any other.
                        verified = true;
                        self.refresh(area, deadline - now).await?;
                        continue;
                    }
                    return Ok(match changes {
                        None => Change::None,
                        Some((first, latest)) if now >= latest + settle => Change::Settled {
                            first: first - start,
                            last: latest - start,
                        },
                        Some((first, _)) => Change::Unsettled { first: first - start },
                    });
                }
            }
        }
    }

    /// Marks a tool that needs the update stream until the guard drops.
    fn busy(&self) -> Busy<'_> {
        self.activity.send_modify(|a| {
            a.busy += 1;
            a.used = Some(Instant::now());
        });
        Busy(&self.activity)
    }
}

/// What the background task publishes.
struct Shared {
    options: StartOptions,
    coverage: Arc<RwLock<Coverage>>,
    generation: Arc<AtomicU64>,
    framebuffer: Arc<RwLock<Framebuffer>>,
    frames: watch::Sender<u64>,
    state: watch::Sender<State>,
    activity: Arc<watch::Sender<Activity>>,
    /// Refreshes on the wire, waiting for an update that covers them.
    refreshes: Mutex<Vec<Refresh>>,
}

/// A poisoned lock means a reader panicked mid-paint; the pixels are still pixels, so carry on.
fn read<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

fn write<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(PoisonError::into_inner)
}

/// 0.5 s, doubling to 30 s.
fn backoff(failures: u32) -> Duration {
    (Duration::from_millis(500) * 2u32.saturating_pow(failures.min(6))).min(MAX_BACKOFF)
}

async fn run(config: SessionConfig, shared: Shared, mut outgoing: mpsc::Receiver<Outgoing>, mut first: Option<(Wire, Negotiated)>) {
    let mut failures = 0;
    let mut ever_connected = false;
    loop {
        if shared.activity.borrow().idle_for(config.idle.disconnect) {
            // Connect only for a tool: a session nobody uses never touches the server.
            shared.state.send_replace(State::Idle);
            let mut activity = shared.activity.subscribe();
            discarding(&mut outgoing, async {
                let _ = activity.wait_for(|a| !a.idle_for(config.idle.disconnect)).await;
            })
            .await;
            failures = 0;
        }
        shared.refreshes.lock().unwrap_or_else(PoisonError::into_inner).clear();
        shared.state.send_replace(State::Connecting);
        let mut connected = false;
        let error = match connection(&config, &shared, &mut outgoing, &mut connected, first.take()).await {
            Ok(()) => {
                info!(after = ?config.idle.disconnect, "disconnected: no tool has called");
                continue;
            }
            Err(error) => error,
        };
        let message = format!("{error:#}");

        ever_connected |= connected;
        let refused = error
            .downcast_ref::<std::io::Error>()
            .is_some_and(|e| matches!(e.kind(), std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::InvalidInput));
        if error.is::<AuthError>() || (!ever_connected && refused) {
            warn!(error = %message, "giving up");
            shared.state.send_replace(State::Failed(message));
            return;
        }
        if connected {
            failures = 0;
        }
        let retry_in = backoff(failures);
        failures += 1;
        warn!(error = %message, retry_in = ?retry_in, "disconnected");
        shared.state.send_replace(State::Retrying { error: message, retry_in });
        discarding(&mut outgoing, sleep_until(Instant::now() + retry_in)).await;
    }
}

/// Runs `until`, dropping whatever tools queue meanwhile: replaying a stale click after
/// reconnecting could land on whatever is on screen by then. A dropped refresh tells its waiter
/// it failed.
async fn discarding(outgoing: &mut mpsc::Receiver<Outgoing>, until: impl Future<Output = ()>) {
    let mut until = pin!(until);
    loop {
        tokio::select! {
            () = &mut until => return,
            _ = next_outgoing(outgoing) => {}
        }
    }
}

/// The next queued input or refresh.
async fn next_outgoing(outgoing: &mut mpsc::Receiver<Outgoing>) -> Outgoing {
    match outgoing.recv().await {
        Some(next) => next,
        // Only once the `Session` is gone, which stops this task anyway.
        None => std::future::pending().await,
    }
}

/// Resolves once no tool has used the session for `period`.
async fn until_idle(activity: &watch::Sender<Activity>, period: Duration) {
    let mut seen = activity.subscribe();
    loop {
        let current = *seen.borrow_and_update();
        if current.idle_for(period) {
            return;
        }
        // A busy tool says when it finishes; otherwise look again when the period would be up. A
        // period past what the clock can hold never ends.
        match current.used.filter(|_| current.busy == 0).and_then(|used| used.checked_add(period)) {
            Some(up) => {
                let _ = timeout_at(up, seen.changed()).await;
            }
            None => {
                let _ = seen.changed().await;
            }
        }
    }
}

async fn dial(host: &str, port: u16) -> Res<TcpStream> {
    let tcp = timeout(CONNECT_TIMEOUT, TcpStream::connect((host, port)))
        .await
        .map_err(|_| anyhow!("timed out connecting to {host}:{port}"))?
        .with_context(|| format!("cannot connect to {host}:{port}"))?;
    tcp.set_nodelay(true)?;
    let keepalive = socket2::TcpKeepalive::new().with_time(KEEPALIVE_IDLE).with_interval(KEEPALIVE_INTERVAL);
    socket2::SockRef::from(&tcp).set_tcp_keepalive(&keepalive)?;

    Ok(tcp)
}

async fn connection(config: &SessionConfig, shared: &Shared, outgoing: &mut mpsc::Receiver<Outgoing>, connected: &mut bool, first: Option<(Wire, Negotiated)>) -> Res<()> {
    // A new connection streams from its first frame.
    shared.activity.send_if_modified(|a| {
        a.paused = false;
        false
    });
    let (host, port) = (config.host.as_str(), config.port);
    let (mut tcp, start) = match first {
        Some((tcp, start)) => (tcp, Some(start)),
        None => (Wire::open(host, port, shared.options.ssh.as_deref()).await?, None),
    };
    let done = timeout(HANDSHAKE_TIMEOUT, async {
        match start {
            Some(start) => setup::finish(&mut tcp.io, start, &config.credentials).await,
            None => handshake(&mut tcp.io, &config.credentials).await,
        }
    })
    .await
    .map_err(|_| anyhow!("timed out in the RFB handshake with {host}:{port}"))??;
    let (width, height) = (done.init.width, done.init.height);
    info!(name = %done.init.name, width, height, version = %done.version, security = %security::name(done.security), "connected");
    {
        let mut fb = write(&shared.framebuffer);
        shared.generation.fetch_add(1, Ordering::AcqRel);
        *fb = Framebuffer::new(width, height);
        write(&shared.coverage).reset(fb.bounds());
    }

    let full = Rect::new(0, 0, width, height);
    let initial = shared
        .options
        .region
        .and_then(|r| ScreenSpace::new(width, height, DEFAULT_MAX_EDGE).to_framebuffer_rect(&r).ok())
        .filter(|area| area.area() > 0 && *area != full);
    let (rd, mut wr) = tokio::io::split(tcp.io);
    let mut out = Vec::with_capacity(64);
    for message in [
        ClientMessage::SetPixelFormat(PixelFormat::RGBX),
        ClientMessage::SetEncodings(encoding::PREFERRED),
        ClientMessage::UpdateRequest {
            incremental: false,
            area: initial.unwrap_or(full),
        },
    ] {
        message.encode(&mut out);
    }
    wr.write_all(&out).await?;

    let desktop = Desktop {
        name: done.init.name,
        version: done.version,
        apple: done.apple,
        security: done.security,
    };
    shared.state.send_replace(State::Initialized(desktop.clone()));
    let (updated_tx, updated_rx) = mpsc::unbounded_channel();
    let mut rd = BufReader::with_capacity(READ_BUFFER, rd);
    tokio::select! {
        result = read_loop(&mut rd, shared, desktop, &updated_tx, connected, initial) => result.map(|never| match never {}),
        result = write_loop(&mut wr, shared, outgoing, updated_rx, config.idle.pause) => result.map(|never| match never {}),
        () = until_idle(&shared.activity, config.idle.disconnect) => {
            // Before the socket closes, so no tool takes this connection for a live one.
            shared.state.send_replace(State::Idle);
            Ok(())
        }
    }
}

/// The reader tells the writer each update has landed, and the desktop's current size.
struct Updated {
    resized: bool,
    width: u16,
    height: u16,
}

async fn read_loop(
    rd: &mut BufReader<impl tokio::io::AsyncRead + Unpin>,
    shared: &Shared,
    desktop: Desktop,
    updated: &mpsc::UnboundedSender<Updated>,
    connected: &mut bool,
    mut initial: Option<Rect>,
) -> Res<Infallible> {
    let mut reader = MessageReader::new();
    loop {
        let size = {
            let fb = read(&shared.framebuffer);
            (fb.width(), fb.height())
        };
        if reader.read(rd, size).await? != ServerMessage::FramebufferUpdate {
            continue;
        }
        let (applied, width, height) = {
            let mut fb = write(&shared.framebuffer);
            let mut coverage = write(&shared.coverage);
            let applied = reader.apply_tracked(&mut fb, &mut coverage)?;
            if applied.resized {
                initial = None;
                *connected = false;
                shared.state.send_replace(State::Initialized(desktop.clone()));
            }
            (applied, fb.width(), fb.height())
        };
        if !*connected && !applied.resized && applied.damage.is_empty() {
            // A capability announcement may precede the requested pixels.
            continue;
        }
        shared.frames.send_modify(|frame| *frame += 1);
        {
            let mut refreshes = shared.refreshes.lock().unwrap_or_else(PoisonError::into_inner);
            if applied.resized {
                refreshes.clear();
            }
            let known = read(&shared.coverage);
            for refresh in refreshes.extract_if(.., |r| {
                if r.done.is_closed() || r.area.is_covered_by(&applied.damage) {
                    return true;
                }
                if !applied.damage.iter().any(|rect| rect.intersects(&r.area)) {
                    return false;
                }
                let bounds = Rect::new(0, 0, width, height);
                let received = r.received.get_or_insert_with(|| {
                    let mut c = Coverage::default();
                    c.reset(bounds);
                    c
                });
                for &rect in &applied.damage {
                    received.paint(rect);
                }
                if r.area == bounds { received.covers_known(&known) } else { received.contains(r.area) }
            }) {
                // A waiter that has given up is fine.
                let _ = refresh.done.send(());
            }
        }
        // A crop can satisfy its caller while the desktop is still loading.
        // Ask for the full screen once, then let the server finish all monitors.
        let expand = initial.take().is_some() || applied.resized;
        if expand {
            write(&shared.coverage).restart_extents();
        }
        if !expand && !*connected && !applied.damage.is_empty() && (!desktop.apple || read(&shared.coverage).spans()) {
            *connected = true;
            shared.state.send_replace(State::Connected(desktop.clone()));
        }
        if expand || *connected {
            updated.send(Updated { resized: expand, width, height }).map_err(|_| anyhow!("the writer stopped"))?;
        }
    }
}

async fn write_loop(
    wr: &mut (impl tokio::io::AsyncWrite + Unpin),
    shared: &Shared,
    outgoing: &mut mpsc::Receiver<Outgoing>,
    mut updated: mpsc::UnboundedReceiver<Updated>,
    pause: Duration,
) -> Res<Infallible> {
    let mut out = Vec::with_capacity(64);
    let mut request: Option<ClientMessage> = None;
    let mut next_request = Instant::now();
    loop {
        out.clear();
        let mut receipt = None;
        tokio::select! {
            done = updated.recv() => {
                let done = done.context("the reader stopped")?;
                // Ask again only while tools are calling. `Session::ready` catches up on the
                // next one, and that refresh's update starts the stream again.
                let mut paused = false;
                shared.activity.send_if_modified(|a| {
                    a.paused = a.idle_for(pause);
                    paused = a.paused;
                    false
                });
                // After a resize, ask for the whole new desktop.
                request = (done.resized || !paused).then(|| ClientMessage::UpdateRequest {
                    incremental: !done.resized,
                    area: Rect::new(0, 0, done.width, done.height),
                });
                continue;
            }
            next = next_outgoing(outgoing) => match next {
                Outgoing::Message(message, generation, ack) => {
                    if ack.is_closed() || generation != shared.generation.load(Ordering::Acquire) {
                        continue;
                    }
                    message.encode(&mut out);
                    receipt = Some(ack);
                }
                Outgoing::Refresh(refresh) => {
                    // A non-incremental request makes the server send the whole area. An update
                    // already in flight that happens to cover it also counts: a one-round-trip
                    // window, and RFB has no way to tell the two apart without the Fence extension.
                    ClientMessage::UpdateRequest { incremental: false, area: refresh.area }.encode(&mut out);
                    shared.refreshes.lock().unwrap_or_else(PoisonError::into_inner).push(refresh);
                }
            },
            () = sleep_until(next_request), if request.is_some() => {
                if let Some(message) = request.take() {
                    message.encode(&mut out);
                }
                next_request = Instant::now() + MIN_UPDATE_INTERVAL;
            }
        }
        wr.write_all(&out).await.context("writing to the server")?;
        if let Some(ack) = receipt {
            let _ = ack.send(());
        }
    }
}

#[cfg(test)]
mod unit {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn backoff_doubles_up_to_a_cap() {
        let delays: Vec<u64> = (0..9).map(|n| backoff(n).as_millis().try_into().unwrap_or(u64::MAX)).collect();
        assert_eq!(delays, [500, 1000, 2000, 4000, 8000, 16000, 30000, 30000, 30000]);
    }

    #[test]
    fn states_read_well() {
        let desktop = Desktop {
            name: "Mac".into(),
            version: Version::V3_8,
            apple: true,
            security: security::ARD,
        };
        assert_eq!(State::Connected(desktop).to_string(), "connected to \"Mac\" (RFB 3.8, Apple login (30))");
        assert_eq!(
            State::Retrying {
                error: "connection reset".into(),
                retry_in: Duration::from_millis(1500)
            }
            .to_string(),
            "disconnected (connection reset); retrying in 2s"
        );
    }
}
