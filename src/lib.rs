pub mod config;
mod ocr;

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
pub use peephole::credentials::Credentials;
use peephole::{
    framebuffer::{Framebuffer, Rect},
    mcp::Peephole,
    screenshot::{DEFAULT_MAX_EDGE, Region, ScreenSpace},
    session::{Idle, Session, SessionConfig},
};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::time::{sleep, timeout};

pub struct Mac {
    client: Peephole,
    session: Arc<Session>,
    readings: ocr::Readings,
}

pub fn image(reply: &Value) -> Result<Vec<u8>> {
    Ok(STANDARD.decode(
        reply["content"][0]["data"]
            .as_str()
            .context("Missing PNG")?,
    )?)
}
fn answer(text: impl Into<String>) -> Value {
    json!({"content":[{"type":"text","text":text.into()}]})
}
fn required<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .with_context(|| format!("Missing {key}"))
}
fn checked_target<'a>(
    hits: &'a [ocr::Hit],
    old: &Framebuffer,
    now: &Framebuffer,
) -> Result<&'a ocr::Hit> {
    ensure!(
        hits.len() == 1,
        "Found {} exact OCR lines. Need exactly one. Inspect a screenshot.",
        hits.len()
    );
    let hit = &hits[0];
    ensure!(
        hit.confidence >= 0.5,
        "Low OCR confidence; inspect a screenshot"
    );
    ensure!(
        old.bounds() == now.bounds(),
        "Display changed during recognition"
    );
    let space = ScreenSpace::new(old.width(), old.height(), DEFAULT_MAX_EDGE);
    space.to_framebuffer(hit.x, hit.y)?;
    let x = hit.x.saturating_sub(80);
    let y = hit.y.saturating_sub(16);
    let area = space.to_framebuffer_rect(&Region {
        x,
        y,
        width: (space.width - x).min(160),
        height: (space.height - y).min(32),
    })?;
    ensure!(
        old.crop(&area)? == now.crop(&area)?,
        "Target changed during recognition. Inspect a fresh screenshot"
    );
    Ok(hit)
}

pub fn text_budget(args: &Value) -> Duration {
    Duration::from_millis(args["timeout_ms"].as_u64().unwrap_or(5000).min(60000))
}

fn project(hits: &mut [ocr::Hit], area: Rect, space: &ScreenSpace) {
    let map = |offset: u16, v: u32, max: u32| {
        (((f64::from(offset) + f64::from(v)) / space.scale).floor() as u32).min(max - 1)
    };
    for hit in hits {
        hit.x = map(area.x, hit.x, space.width);
        hit.y = map(area.y, hit.y, space.height);
    }
}

impl Mac {
    pub async fn connect(address: String, port: u16, credentials: Credentials) -> Result<Self> {
        ensure!(
            credentials.username.is_some() && credentials.password.is_some(),
            "Mac account required"
        );
        let session = Arc::new(Session::spawn(SessionConfig {
            host: address,
            port,
            credentials,
            view_only: false,
            idle: Idle::default(),
        }));
        Self::from_session(session, Duration::from_secs(40)).await
    }

    pub async fn from_profile(profile: config::Profile) -> Result<Self> {
        let started = tokio::time::Instant::now();
        let session = Session::apple_profile(
            profile.address.clone(),
            profile.port.unwrap_or(5900),
            profile.resolve(),
        )
        .await?;
        let remaining = Duration::from_secs(40).saturating_sub(started.elapsed());
        Self::from_session(Arc::new(session), remaining).await
    }

    async fn from_session(session: Arc<Session>, remaining: Duration) -> Result<Self> {
        session.metadata(remaining).await?;
        Ok(Self {
            client: Peephole::new(session.clone(), DEFAULT_MAX_EDGE),
            session,
            readings: ocr::Readings::default(),
        })
    }
    pub async fn screenshot(&self) -> Result<Vec<u8>> {
        self.frame_ready().await?;
        let shot = self.client.screenshot_impl(Default::default()).await?;
        let msg = serde_json::to_value(shot)?;
        ensure!(
            !msg["content"][1]["text"]
                .as_str()
                .unwrap_or("")
                .contains("may predate"),
            "No fresh frame"
        );
        image(&msg)
    }
    async fn text(&self, action: &str, args: &Value) -> Result<Value> {
        let query = if action == "text" {
            String::new()
        } else {
            required(args, "text")?.trim().to_lowercase()
        };
        let region =
            serde_json::from_value::<Option<peephole::mcp::RegionParam>>(args["region"].clone())?
                .map(Region::from);
        ensure!(
            action != "click_text" || region.is_none(),
            "Scope find to a region, then use its full-screen coordinates. click_text requires a unique match across the screen."
        );
        if matches!(action, "wait_text" | "wait_gone") {
            let budget = text_budget(args);
            return timeout(budget, self.recognize(action, &query, region))
                .await
                .context("Text condition timed out")?;
        }
        self.recognize(action, &query, region).await
    }

    async fn recognize(&self, action: &str, query: &str, region: Option<Region>) -> Result<Value> {
        loop {
            self.session.ready(Duration::from_secs(40)).await?;
            let bounds = self.session.framebuffer().bounds();
            let space = ScreenSpace::new(bounds.width, bounds.height, DEFAULT_MAX_EDGE);
            let area = match region {
                Some(r) => space.to_framebuffer_rect(&r)?,
                None => bounds,
            };
            ensure!(
                self.session.freshen(area, Duration::from_secs(5)).await?,
                "Stale frame"
            );
            let native = cfg!(target_os = "macos") || region.is_some();
            let known = {
                let current = self.session.framebuffer();
                ensure!(
                    current.bounds() == bounds,
                    "Display changed during recognition"
                );
                match self.readings.recall(&current, &area, native) {
                    Some(reading) => Ok(reading),
                    None if region.is_some() => Err(current.cropped(&area)?),
                    None => Err(current.clone()),
                }
            };
            let reading = match known {
                Ok(reading) => reading,
                Err(fb) => {
                    let (hits, fb) = ocr::read(fb, native).await?;
                    self.readings.keep(hits, fb, native, &bounds)
                }
            };
            let original = &reading.pixels;
            let mut hits = reading.hits.clone();
            if native {
                project(&mut hits, area, &space);
            }
            ensure!(
                self.session.framebuffer().bounds() == bounds,
                "Display changed during recognition"
            );
            let matches: Vec<_> = hits
                .into_iter()
                .filter(|h| {
                    if action == "click_text" {
                        h.text.trim().to_lowercase() == query
                    } else {
                        h.text.to_lowercase().contains(query)
                    }
                })
                .collect();
            match action {
                "click_text" => {
                    let h = checked_target(&matches, original, &self.session.framebuffer())?;
                    return Ok(serde_json::to_value(
                        self.client
                            .click_impl(peephole::mcp::ClickParams {
                                x: h.x,
                                y: h.y,
                                button: None,
                                count: None,
                            })
                            .await?,
                    )?);
                }
                "wait_text" if matches.is_empty() => {}
                "wait_gone" if !matches.is_empty() => {}
                _ => return Ok(answer(serde_json::to_string(&matches)?)),
            }
            // Only a failed text wait reaches this point. Avoid running OCR on
            // unchanged pixels, including updates with no visible differences.
            while self.session.framebuffer().matches(&area, original.pixels()) {
                sleep(Duration::from_millis(150)).await;
                self.session.ready(Duration::from_secs(40)).await?;
            }
        }
    }
    async fn frame_ready(&self) -> Result<()> {
        if !matches!(self.session.state(), peephole::session::State::Connected(_)) {
            self.session.ready(Duration::from_secs(40)).await?;
        }
        Ok(())
    }
    pub async fn call(&self, name: &str, args: Value) -> Result<Value> {
        let client = &self.client;
        if !matches!(name, "connect" | "screen_info" | "wait_text" | "wait_gone") {
            self.frame_ready().await?;
        }
        if name == "scroll" && args["dx"].as_i64().unwrap_or_default() != 0 {
            bail!(
                "Horizontal scroll disabled on Mac targets because some servers interpret it as a click"
            );
        }
        let result = match name {
            "connect" | "screen_info" => {
                self.session.metadata(Duration::from_secs(16)).await?;
                client.screen_info_impl().await
            }
            "screenshot" => {
                client
                    .screenshot_impl(serde_json::from_value(args)?)
                    .await?
            }
            "wait_for_change" => client.wait_impl(serde_json::from_value(args)?).await?,
            "move" => client.move_impl(serde_json::from_value(args)?).await?,
            "click" => client.click_impl(serde_json::from_value(args)?).await?,
            "drag" => client.drag_impl(serde_json::from_value(args)?).await?,
            "scroll" => client.scroll_impl(serde_json::from_value(args)?).await?,
            "key" => client.key_impl(serde_json::from_value(args)?).await?,
            "type_text" => client.type_impl(serde_json::from_value(args)?).await?,
            "key_down" | "key_up" => {
                client
                    .key_state(required(&args, "key")?, name == "key_down")
                    .await?;
                return Ok(answer(name));
            }
            "pointer" => {
                let mask = serde_json::from_value(args["mask"].clone())?;
                client
                    .pointer_state(serde_json::from_value(args)?, mask)
                    .await?;
                return Ok(answer(name));
            }
            "text" | "find" | "wait_text" | "wait_gone" | "click_text" => {
                return self.text(name, &args).await;
            }
            _ => bail!("Unknown action {name}"),
        };
        Ok(serde_json::to_value(result)?)
    }
}

pub fn tools() -> Vec<Value> {
    let mut tools: Vec<Value> = Peephole::tools()
        .into_iter()
        .map(|t| serde_json::to_value(t).unwrap())
        .collect();
    for (name, desc) in [
        (
            "connect",
            "Connect to a saved Mac and report screen geometry",
        ),
        ("disconnect", "Close the shared connection to this Mac"),
        (
            "text",
            "Read visible lines using local OCR. Coordinates match a default screenshot",
        ),
        ("find", "Find OCR lines containing text"),
        (
            "click_text",
            "Click one unique exact OCR line for an ordinary control. Verify the result",
        ),
        ("wait_text", "Wait until text appears"),
        ("wait_gone", "Wait until text disappears"),
        (
            "pointer",
            "Move with button mask: 1 left, 2 middle, 4 right, 0 release",
        ),
        ("key_down", "Hold one key; pair with key_up"),
        ("key_up", "Release a held key"),
    ] {
        let mut props = json!({});
        let mut required = vec![];
        for field in match name {
            "find" | "click_text" | "wait_text" | "wait_gone" => vec!["text"],
            "key_down" | "key_up" => vec!["key"],
            "pointer" => vec!["x", "y", "mask"],
            _ => vec![],
        } {
            props[field] = json!({"type":if name=="pointer"{"integer"}else{"string"}});
            required.push(field);
        }
        if matches!(name, "text" | "find" | "wait_text" | "wait_gone") {
            props["region"] = json!({"type":"object","description":"Optional crop in default screenshot pixels. OCR returns full-screen centers.","properties":{
                "x":{"type":"integer","minimum":0},"y":{"type":"integer","minimum":0},
                "width":{"type":"integer","minimum":1},"height":{"type":"integer","minimum":1}},
                "required":["x","y","width","height"]});
        }
        if name.starts_with("wait_") {
            props["timeout_ms"] = json!({"type":"integer","minimum":0,"maximum":60000});
        }
        tools.push(json!({"name":name,"description":desc,"inputSchema":{"type":"object","properties":props,"required":required}}));
    }
    for t in &mut tools {
        if t["name"] == "screenshot" {
            t["description"] = json!(
                "Use max_edge 768 for layout, region for detail, or omit both for direct click coordinates. For text-only clients use find or text instead."
            );
        }
        if t["name"] == "scroll" {
            t["description"] = json!("Scroll vertically at x,y. Positive dy scrolls down.");
            t["inputSchema"]["properties"]
                .as_object_mut()
                .unwrap()
                .remove("dx");
        }
        let schema = &mut t["inputSchema"];
        schema["properties"]["host"] = json!({"type":"string","description":"Configured Mac profile or local. Confirm the target before input."});
        if !schema["required"].is_array() {
            schema["required"] = json!([]);
        }
        schema["required"]
            .as_array_mut()
            .unwrap()
            .push(json!("host"));
    }
    tools
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regions_are_optional_and_read_only() {
        for t in tools() {
            let schema = &t["inputSchema"];
            let optional = matches!(
                t["name"].as_str(),
                Some("text" | "find" | "wait_text" | "wait_gone")
            );
            if optional {
                assert!(schema["properties"]["region"].is_object());
                assert!(
                    !schema["required"]
                        .as_array()
                        .unwrap()
                        .contains(&json!("region"))
                );
            }
            if t["name"] == "click_text" {
                assert!(schema["properties"]["region"].is_null());
            }
        }
    }

    #[test]
    fn every_tool_requires_a_target() {
        let list = tools();
        assert!(list.len() >= 18);
        for t in list {
            assert!(
                t["inputSchema"]["required"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("host"))
            );
        }
    }
}

#[cfg(test)]
mod targeting {
    use super::*;
    fn hit() -> ocr::Hit {
        ocr::Hit {
            text: "Example".into(),
            x: 32,
            y: 16,
            confidence: 0.9,
        }
    }
    #[test]
    fn refuses_ambiguous_uncertain_or_changed_targets() {
        let fb = Framebuffer::new(64, 32);
        assert!(checked_target(&[hit()], &fb, &fb).is_ok());
        assert!(checked_target(&[hit(), hit()], &fb, &fb).is_err());
        assert!(checked_target(&[], &fb, &fb).is_err());
        assert!(
            checked_target(
                &[ocr::Hit {
                    confidence: 0.1,
                    ..hit()
                }],
                &fb,
                &fb
            )
            .is_err()
        );
        assert!(checked_target(&[hit()], &fb, &Framebuffer::new(32, 64)).is_err());
        let mut edited = fb.clone();
        edited.fill(&edited.bounds(), [10, 20, 30]).unwrap();
        assert!(checked_target(&[hit()], &fb, &edited).is_err());
    }
}

#[cfg(test)]
mod discovery {
    use super::*;
    #[test]
    fn cropped_ocr_offsets_retina_coordinates_and_clamps_edges() {
        let space = ScreenSpace::new(3136, 2000, 1568);
        let area = Rect::new(200, 400, 400, 200);
        let mut hits = vec![ocr::Hit {
            text: "test".into(),
            x: 100,
            y: 60,
            confidence: 1.,
        }];
        project(&mut hits, area, &space);
        assert_eq!((hits[0].x, hits[0].y), (150, 230));
        hits[0].x = 3136;
        hits[0].y = 2000;
        project(&mut hits, Rect::new(0, 0, 3136, 2000), &space);
        assert_eq!((hits[0].x, hits[0].y), (1567, 999));
    }
    #[test]
    fn cropped_wait_ignores_changes_outside_its_area() {
        let mut fb = Framebuffer::new(100, 80);
        let area = Rect::new(10, 20, 30, 40);
        let sample = fb.cropped(&area).unwrap();
        fb.fill(&Rect::new(0, 0, 4, 4), [255, 0, 0]).unwrap();
        assert!(fb.matches(&area, sample.pixels()));
        fb.fill(&Rect::new(20, 30, 1, 1), [1, 2, 3]).unwrap();
        assert!(!fb.matches(&area, sample.pixels()));
    }
}

#[cfg(test)]
mod reuse {
    use super::*;
    use std::sync::Mutex;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
    };

    const SIZE: (u16, u16) = (64, 32);

    /// A flat grey screen that ignores incremental requests, as Apple's does while a menu is open:
    /// only an outright refresh shows a change. Logs those refreshes.
    #[derive(Default)]
    struct Screen {
        shade: u8,
        refreshes: usize,
    }

    async fn serve(mut s: TcpStream, screen: Arc<Mutex<Screen>>) -> std::io::Result<()> {
        s.write_all(b"RFB 003.008\n").await?;
        s.read_exact(&mut [0; 12]).await?;
        s.write_all(&[1, 1]).await?;
        s.read_u8().await?;
        s.write_u32(0).await?;
        s.read_u8().await?;
        s.write_u16(SIZE.0).await?;
        s.write_u16(SIZE.1).await?;
        s.write_all(&[0; 16]).await?;
        s.write_u32(0).await?;
        loop {
            match s.read_u8().await? {
                0 => drop(s.read_exact(&mut [0; 19]).await?),
                2 => {
                    s.read_u8().await?;
                    let count = usize::from(s.read_u16().await?);
                    s.read_exact(&mut vec![0; count * 4]).await?;
                }
                3 => {
                    let mut request = [0; 9];
                    s.read_exact(&mut request).await?;
                    if request[0] != 0 {
                        continue;
                    }
                    let shade = {
                        let mut screen = screen.lock().unwrap();
                        screen.refreshes += 1;
                        screen.shade
                    };
                    let area = &request[1..];
                    let side =
                        |at: usize| usize::from(u16::from_be_bytes([area[at], area[at + 1]]));
                    let mut update = vec![0, 0, 0, 1];
                    update.extend(area);
                    update.extend([0; 4]);
                    update.extend(vec![shade; side(4) * side(6) * 4]);
                    s.write_all(&update).await?;
                }
                4 => drop(s.read_exact(&mut [0; 7]).await?),
                _ => drop(s.read_exact(&mut [0; 5]).await?),
            }
        }
    }

    /// A planted reading stands in for the OCR engine, which not every test host has.
    #[tokio::test]
    async fn repeated_reads_reuse_a_frame_but_input_still_forces_a_refresh() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let screen = Arc::new(Mutex::new(Screen {
            shade: 90,
            refreshes: 0,
        }));
        let shared = screen.clone();
        tokio::spawn(async move { serve(listener.accept().await.unwrap().0, shared).await });
        let session = Arc::new(Session::spawn(SessionConfig {
            host: "127.0.0.1".into(),
            port,
            credentials: Credentials::default(),
            view_only: false,
            idle: Idle::default(),
        }));
        let mac = Mac::from_session(session, Duration::from_secs(5))
            .await
            .unwrap();
        mac.frame_ready().await.unwrap();
        let planted = ocr::Hit {
            text: "Planted".into(),
            x: 20,
            y: 10,
            confidence: 1.,
        };
        let seen = mac.session.framebuffer().clone();
        let whole = seen.bounds();
        mac.readings
            .keep(vec![planted], seen, cfg!(target_os = "macos"), &whole);
        let find = || async {
            mac.call("find", json!({"text":"planted"}))
                .await
                .map(|r| r["content"][0]["text"].as_str().unwrap().to_owned())
        };
        let refreshes = || screen.lock().unwrap().refreshes;

        let first = find().await.unwrap();
        assert!(first.contains("\"x\":20,\"y\":10"), "{first}");
        assert_eq!(find().await.unwrap(), first);
        assert_eq!(refreshes(), 1);

        mac.call("move", json!({"x":1,"y":1})).await.unwrap();
        assert_eq!(find().await.unwrap(), first, "same pixels after input");
        assert_eq!(refreshes(), 2, "input makes the next read ask the server");

        mac.call("move", json!({"x":2,"y":1})).await.unwrap();
        screen.lock().unwrap().shade = 91;
        // Without an OCR engine this is an error. Either way the old text is gone.
        assert!(!find().await.is_ok_and(|text| text.contains("Planted")));
        assert_eq!(refreshes(), 3);
    }
}
