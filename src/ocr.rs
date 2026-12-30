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
pub fn recognize(png: &[u8]) -> Result<Vec<Hit>> {
    use std::ffi::{CStr, c_char};
    unsafe extern "C" {
        fn bs_vision(p: *const u8, len: usize, w: f64, h: f64) -> *mut c_char;
        fn bs_free(s: *mut c_char);
    }
    ensure!(png.len() >= 24, "Invalid PNG");
    let dim = |i| u32::from_be_bytes(png[i..i + 4].try_into().unwrap()) as f64;
    // SAFETY: the synchronous bridge borrows the PNG and returns an owned C string.
    unsafe {
        let out = bs_vision(png.as_ptr(), png.len(), dim(16), dim(20));
        ensure!(!out.is_null(), "Apple Vision failed");
        let result = serde_json::from_slice(CStr::from_ptr(out).to_bytes());
        bs_free(out);
        Ok(result?)
    }
}

#[cfg(not(target_os = "macos"))]
pub fn recognize(png: &[u8]) -> Result<Vec<Hit>> {
    use anyhow::Context;
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let mut child = Command::new("tesseract")
        .args(["stdin", "stdout", "--psm", "11", "tsv"])
        .env("OMP_THREAD_LIMIT", "2")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("Install tesseract-ocr to use text tools")?;
    let write = child.stdin.take().unwrap().write_all(png);
    let output = child.wait_with_output()?;
    write?;
    ensure!(output.status.success(), "Tesseract failed");
    parse_tsv(&String::from_utf8(output.stdout)?)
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
