use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct Hit {
    pub text: String,
    pub x: u32,
    pub y: u32,
    pub confidence: f32,
}

#[cfg(target_os = "macos")]
pub fn recognize(rgb: &[u8], width: u32, height: u32) -> Result<Vec<Hit>> {
    use std::ffi::{CStr, c_char};
    unsafe extern "C" {
        fn bs_vision(p: *const u8, len: usize, w: u32, h: u32) -> *mut c_char;
        fn bs_free(s: *mut c_char);
    }
    ensure!(
        rgb.len() == width as usize * height as usize * 3,
        "Invalid RGB frame"
    );
    // SAFETY: Vision copies the validated RGB buffer and returns an owned C string.
    unsafe {
        let out = bs_vision(rgb.as_ptr(), rgb.len(), width, height);
        ensure!(!out.is_null(), "Apple Vision failed");
        let result = serde_json::from_slice(CStr::from_ptr(out).to_bytes());
        bs_free(out);
        Ok(result?)
    }
}

#[cfg(any(test, not(target_os = "macos")))]
pub async fn tesseract(cmd: &mut tokio::process::Command, png: &[u8]) -> Result<Vec<Hit>> {
    use anyhow::Context;
    use std::process::Stdio;
    use tokio::io::AsyncWriteExt;
    let mut child = cmd
        .args(["stdin", "stdout", "--psm", "11", "tsv"])
        .env("OMP_THREAD_LIMIT", "2")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("Install tesseract-ocr to use text tools")?;
    // Drain stdout concurrently with stdin. Cancellation drops the child.
    let mut input = child.stdin.take().unwrap();
    let write = async move {
        input.write_all(png).await?;
        Ok::<_, std::io::Error>(())
    };
    let (_, output) = tokio::try_join!(write, child.wait_with_output())?;
    ensure!(output.status.success(), "Tesseract failed");
    parse_tsv(std::str::from_utf8(&output.stdout)?)
}

pub async fn read(
    fb: peephole::framebuffer::Framebuffer,
    native: bool,
) -> Result<(Vec<Hit>, peephole::framebuffer::Framebuffer)> {
    let edge = if native {
        u32::from(fb.width().max(fb.height()))
    } else {
        peephole::screenshot::DEFAULT_MAX_EDGE
    };
    #[cfg(target_os = "macos")]
    {
        tokio::task::spawn_blocking(move || {
            let hits = if native {
                ensure!(
                    fb.pixels().iter().any(|&c| c > 8),
                    "Blank frame. Check the display."
                );
                recognize(fb.pixels(), fb.width().into(), fb.height().into())?
            } else {
                let (rgb, w, h) = peephole::screenshot::recognition_rgb(&fb, edge)?;
                recognize(&rgb, w, h)?
            };
            Ok((hits, fb))
        })
        .await?
    }
    #[cfg(not(target_os = "macos"))]
    {
        use peephole::screenshot::{ScreenSpace, render};
        let (png, fb) = tokio::task::spawn_blocking(move || -> Result<_> {
            let space = ScreenSpace::new(fb.width(), fb.height(), edge);
            let shot = render(&fb, &space, None, edge)?;
            ensure!(!shot.black, "Blank frame. Check the display.");
            Ok((shot.png, fb))
        })
        .await??;
        let hits = tokio::time::timeout(
            std::time::Duration::from_secs(15),
            tesseract(&mut tokio::process::Command::new("tesseract"), &png),
        )
        .await
        .map_err(|_| anyhow::anyhow!("Tesseract timed out"))??;
        Ok((hits, fb))
    }
}

#[cfg(any(test, not(target_os = "macos")))]
fn parse_tsv(s: &str) -> Result<Vec<Hit>> {
    let mut rows = Vec::new();
    let mut last = String::new();
    let (mut left, mut top, mut right, mut bottom) = (0, 0, 0, 0);
    for line in s.lines() {
        let c: Vec<_> = line.splitn(12, '\t').collect();
        if c.len() != 12 || c[0] != "5" || c[11].trim().is_empty() {
            continue;
        }
        let id = c[1..5].join("/");
        let (x, y, w, h): (u32, u32, u32, u32) =
            (c[6].parse()?, c[7].parse()?, c[8].parse()?, c[9].parse()?);
        if id != last {
            last = id;
            (left, top, right, bottom) = (x, y, x + w, y + h);
            rows.push(Hit {
                text: String::new(),
                x,
                y,
                confidence: 1.0,
            });
        }
        let row = rows.last_mut().unwrap();
        if !row.text.is_empty() {
            row.text.push(' ')
        }
        row.text.push_str(c[11]);
        left = left.min(x);
        top = top.min(y);
        right = right.max(x + w);
        bottom = bottom.max(y + h);
        row.x = (left + right) / 2;
        row.y = (top + bottom) / 2;
        row.confidence = row.confidence.min(c[10].parse::<f32>()? / 100.);
    }
    Ok(rows)
}

#[test]
fn words_become_one_target_per_line() {
    let input =
        "5\t1\t1\t1\t1\t1\t20\t10\t30\t10\t95\tHello\n5\t1\t1\t1\t1\t2\t60\t10\t40\t10\t88\tWorld";
    let hits = parse_tsv(input).unwrap();
    assert_eq!(
        hits,
        vec![Hit {
            text: "Hello World".into(),
            x: 60,
            y: 15,
            confidence: 0.88
        }]
    );
}

#[tokio::test]
async fn stalled_ocr_is_terminated() {
    use tokio::{
        process::Command,
        time::{Duration, timeout},
    };
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "exec sleep 10"]);
    let budget = Duration::from_millis(100);
    assert!(timeout(budget, tesseract(&mut cmd, &[0; 3])).await.is_err());
}
