//! The session's idle behaviour, through the library: it connects for the first tool, stops asking
//! for updates when no tool calls, catches up when one does, and lets go of the server after a
//! longer idle. The server is a mock whose screen never stops changing, like a screensaver.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::{net::SocketAddr, time::Duration};

use peephole::{
    credentials::Credentials,
    framebuffer::Rect,
    session::{Change, Idle, Session, SessionConfig, State},
};
use pretty_assertions::assert_eq;
use support::{
    WAIT,
    video::{FRAME, Request, VideoServer},
};
use tokio::time::sleep;

const WIDTH: u16 = 64;
const HEIGHT: u16 = 48;
const FULL: Rect = Rect::new(0, 0, WIDTH, HEIGHT);
/// Short, so the tests take seconds; every wait below allows several of these.
const PAUSE: Duration = Duration::from_millis(300);
/// Pauses, but stays connected for the length of a test.
const PAUSING: Idle = Idle {
    pause: PAUSE,
    disconnect: Duration::from_mins(1),
};
/// Painted while nobody is looking, outside `FRAME`, so only a full fetch brings it.
const MARK: Rect = Rect::new(32, 24, 8, 8);
const MARK_RGB: [u8; 3] = [250, 20, 120];

fn session(addr: SocketAddr, view_only: bool, idle: Idle) -> Session {
    Session::spawn(SessionConfig {
        host: "127.0.0.1".to_owned(),
        port: addr.port(),
        credentials: Credentials::default(),
        view_only,
        idle,
    })
}

fn pixel(session: &Session, at: Rect) -> [u8; 3] {
    session.framebuffer().crop(&Rect::new(at.x, at.y, 1, 1)).unwrap().try_into().unwrap()
}

/// Waits out the stream after the last tool, and returns the requests made by then.
async fn paused(server: &VideoServer) -> usize {
    sleep(PAUSE * 4).await;
    server.requests().len()
}

#[tokio::test]
async fn connects_for_the_first_tool_and_stops_asking_when_no_tool_calls() {
    let server = VideoServer::start(WIDTH, HEIGHT).await;
    let session = session(server.addr, false, PAUSING);

    // An eager session would have connected by now.
    sleep(PAUSE).await;
    assert_eq!((server.connections(), session.state()), (0, State::Idle));

    session.ready(WAIT).await.unwrap();
    let asked = paused(&server).await;
    let incremental = server.requests().iter().filter(|r| r.incremental).count();
    assert!(incremental >= 2, "the stream runs while in use: {:?}", server.requests());
    sleep(PAUSE * 3).await;
    assert_eq!(server.requests().len(), asked, "an idle session asks for nothing");

    // The screen moved on unseen, so the next tool waits for the whole frame, and the stream
    // starts again.
    server.paint(MARK, MARK_RGB);
    session.ready(WAIT).await.unwrap();
    assert_eq!(pixel(&session, MARK), MARK_RGB);
    let resumed = server.wait_for_requests(asked + 2).await;
    assert_eq!(resumed[asked], Request { incremental: false, area: FULL });
    assert!(resumed[asked + 1].incremental, "{resumed:?}");
}

#[tokio::test]
async fn a_view_only_session_catches_up_after_a_pause_too() {
    let server = VideoServer::start(WIDTH, HEIGHT).await;
    let session = session(server.addr, true, PAUSING);

    session.ready(WAIT).await.unwrap();
    paused(&server).await;
    server.paint(MARK, MARK_RGB);
    session.ready(WAIT).await.unwrap();
    assert_eq!(pixel(&session, MARK), MARK_RGB);
}

#[tokio::test]
async fn a_long_wait_keeps_the_stream_going() {
    let server = VideoServer::start(WIDTH, HEIGHT).await;
    let session = session(server.addr, false, PAUSING);
    session.ready(WAIT).await.unwrap();

    // Had the stream paused a `PAUSE` in, the wait would see it settle well before the timeout.
    let change = session.wait_for_change(FRAME, PAUSE * 5, PAUSE * 3).await.unwrap();
    assert!(matches!(change, Change::Unsettled { .. }), "{change:?}");
}

#[tokio::test]
async fn idle_periods_too_long_for_the_clock_never_end() {
    let server = VideoServer::start(WIDTH, HEIGHT).await;
    let session = session(
        server.addr,
        false,
        Idle {
            pause: Duration::MAX,
            disconnect: Duration::MAX,
        },
    );

    session.ready(WAIT).await.unwrap();
    let asked = server.requests().len();
    server.wait_for_requests(asked + 3).await;
    assert_eq!(server.connections(), 1);
    assert!(matches!(session.state(), State::Connected(_)), "{}", session.state());
}

#[tokio::test]
async fn lets_go_of_the_server_after_a_longer_idle_and_reconnects_for_the_next_tool() {
    let server = VideoServer::start(WIDTH, HEIGHT).await;
    let session = session(server.addr, false, Idle { pause: PAUSE, disconnect: PAUSE * 2 });

    session.ready(WAIT).await.unwrap();
    server.closed().await;
    assert_eq!(session.state(), State::Idle);

    server.paint(MARK, MARK_RGB);
    session.ready(WAIT).await.unwrap();
    assert_eq!(server.connections(), 2);
    assert_eq!(pixel(&session, MARK), MARK_RGB);
}

#[tokio::test]
async fn first_frame_slower_than_pause_is_still_active_work() {
    use support::mock::{self, Message, Screen};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = session(listener.local_addr().unwrap(), false, Idle {
        pause: Duration::from_millis(20),
        disconnect: Duration::from_secs(5),
    });
    let peer = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        mock::accept(&mut stream, b"RFB 003.008\n", WIDTH, HEIGHT).await.unwrap();
        let screen = Screen { width: WIDTH, height: HEIGHT, rgb: vec![120; usize::from(WIDTH) * usize::from(HEIGHT) * 3] };
        while let Ok(kind) = stream.read_u8().await {
            if let Message::Update { area, .. } = mock::read_message(&mut stream, kind).await.unwrap() {
                sleep(Duration::from_millis(100)).await;
                stream.write_all(&screen.update(area)).await.unwrap();
                // Do not send a second full frame. The first one should suffice.
                sleep(Duration::from_secs(2)).await;
                break;
            }
        }
    });
    client.ready(Duration::from_secs(1)).await.unwrap();
    assert_eq!(pixel(&client, MARK), [120; 3]);
    peer.abort();
}

#[tokio::test]
async fn profile_lookup_and_negotiation_overlap_but_failed_lookup_sends_no_login() {
    use tokio::{io::{AsyncReadExt as _, AsyncWriteExt as _},net::TcpListener,sync::oneshot,time::timeout};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = oneshot::channel();
    let peer = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        stream.write_all(b"RFB 003.889\n").await.unwrap();
        let mut greeting = [0; 12];
        stream.read_exact(&mut greeting).await.unwrap();
        assert_eq!(&greeting, b"RFB 003.008\n");
        stream.write_all(&[3, 1, 2, 30]).await.unwrap();
        assert_eq!(stream.read_u8().await.unwrap(), 30);
        tx.send(()).unwrap();
        assert_eq!(stream.read(&mut [0; 1]).await.unwrap(), 0);
    });
    let lookup = async {
        rx.await.unwrap();
        anyhow::bail!("provider unavailable")
    };
    let result = timeout(WAIT, Session::apple_profile("127.0.0.1".into(), port, lookup)).await.unwrap();
    assert_eq!(result.err().unwrap().to_string(), "provider unavailable");
    timeout(WAIT, peer).await.unwrap().unwrap();
}

#[tokio::test]
async fn metadata_precedes_pixels_and_resize_only_is_not_a_frame() {
    use support::mock::{self, Message, Screen};
    use tokio::{io::{AsyncReadExt as _, AsyncWriteExt as _},net::TcpListener,sync::oneshot,time::timeout};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = session(listener.local_addr().unwrap(), false, PAUSING);
    let (paint, go) = oneshot::channel();
    let (sent, announced) = oneshot::channel();
    let peer = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        mock::accept(&mut stream, b"RFB 003.008\n", WIDTH, HEIGHT).await.unwrap();
        loop {
            let kind = stream.read_u8().await.unwrap();
            if let Message::Update { .. } = mock::read_message(&mut stream, kind).await.unwrap() {
                break;
            }
        }
        let mut metadata = vec![0, 0, 0, 1, 0, 0, 0, 0];
        metadata.extend(WIDTH.to_be_bytes());
        metadata.extend(HEIGHT.to_be_bytes());
        metadata.extend((-308i32).to_be_bytes());
        metadata.extend([0; 4]);
        stream.write_all(&metadata).await.unwrap();
        sent.send(()).unwrap();
        go.await.unwrap();
        let screen = Screen { width: WIDTH, height: HEIGHT, rgb: vec![147; usize::from(WIDTH) * usize::from(HEIGHT) * 3] };
        // A virtual desktop can have empty areas outside its displays.
        stream.write_all(&screen.update(MARK)).await.unwrap();
        sleep(Duration::from_secs(3)).await;
    });
    client.metadata(WAIT).await.unwrap();
    timeout(WAIT,announced).await.unwrap().unwrap();
    assert!(timeout(Duration::from_millis(80),client.ready(WAIT)).await.is_err());
    assert!(matches!(client.state(),State::Initialized(_)));
    paint.send(()).unwrap();
    client.ready(WAIT).await.unwrap();
    assert_eq!(pixel(&client,MARK),[147;3]);
    peer.abort();
}

#[tokio::test]
async fn refused_cold_dial_does_not_consume_the_frame_timeout() {
    use tokio::net::TcpListener;
    let addr = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
    let client = session(addr, false, PAUSING);
    let result = tokio::time::timeout(Duration::from_secs(2),client.metadata(WAIT)).await.unwrap();
    assert!(result.is_err());
    assert!(matches!(client.state(),State::Failed(_)));
}

#[tokio::test]
async fn crop_first_then_two_displays_and_a_gap() {
    use peephole::screenshot::{DEFAULT_MAX_EDGE, Region};
    use support::mock::{self, Message, Screen};
    use tokio::{
        io::{AsyncReadExt as _, AsyncWriteExt as _},
        net::TcpListener,
        time::timeout,
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let crop = Region { x: 0, y: 0, width: 8, height: 4 };
    let client = Session::spawn_region(
        SessionConfig {
            host: "127.0.0.1".into(),
            port: listener.local_addr().unwrap().port(),
            credentials: Credentials::default(),
            view_only: true,
            idle: PAUSING,
        },
        crop,
    );
    let (meta, mut stream) = tokio::join!(client.metadata(WAIT), async {
        let (mut stream, _) = timeout(WAIT, listener.accept()).await.unwrap().unwrap();
        mock::accept(&mut stream, b"RFB 003.889\n", WIDTH, HEIGHT).await.unwrap();
        stream
    });
    meta.unwrap();
    let screen = Screen {
        width: WIDTH,
        height: HEIGHT,
        rgb: vec![91; usize::from(WIDTH) * usize::from(HEIGHT) * 3],
    };
    for expected in [Rect::new(0, 0, 8, 4), FULL] {
        loop {
            let kind = timeout(WAIT, stream.read_u8()).await.unwrap().unwrap();
            if let Message::Update { incremental, area } = mock::read_message(&mut stream, kind).await.unwrap() {
                assert!(!incremental);
                assert_eq!(area, expected);
                break;
            }
        }
        if expected != FULL {
            stream.write_all(&screen.update(Rect::new(0, 0, 4, 4))).await.unwrap();
            assert!(timeout(Duration::from_millis(50), client.ready_for(Some(crop), DEFAULT_MAX_EDGE, WAIT)).await.is_err());
            stream.write_all(&screen.update(Rect::new(4, 0, 4, 4))).await.unwrap();
            client.ready_for(Some(crop), DEFAULT_MAX_EDGE, WAIT).await.unwrap();
        }
    }
    stream.write_all(&screen.update(Rect::new(10, 24, 54, 24))).await.unwrap();
    assert!(timeout(Duration::from_millis(80), client.ready(WAIT)).await.is_err());
    stream.write_all(&screen.update(Rect::new(0, 0, 60, 24))).await.unwrap();
    client.ready(WAIT).await.unwrap();
    assert_eq!(pixel(&client, MARK), [91; 3]);
    let gap = Region { x: 0, y: 30, ..crop };
    assert!(client.ready_for(Some(gap), DEFAULT_MAX_EDGE, Duration::from_millis(50)).await.is_err());
}
