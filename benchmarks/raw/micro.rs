#![allow(dead_code)]
#![forbid(unsafe_code)]

mod base;
mod candidate;
mod decode;
mod framebuffer;
mod proto;

use framebuffer::{Framebuffer, Rect};
use std::io::{Read, Write};

const W: u16 = 1933;
const H: u16 = 1081;

fn frame(step: u16, seed: u8) -> (Vec<u8>, Vec<u8>, Vec<Rect>) {
    let mut wire = vec![0; 4];
    let mut expected = vec![0; W as usize * H as usize * 3];
    let mut damage = vec![];
    for y in (0..H).step_by(step.into()) {
        for x in (0..W).step_by(step.into()) {
            let r = Rect::new(x, y, (W - x).min(step), (H - y).min(step));
            damage.push(r);
            for n in [x, y, r.width, r.height] {
                wire.extend(n.to_be_bytes());
            }
            wire.extend([0; 4]);
            for j in y..y + r.height {
                for i in x..x + r.width {
                    let rgb = [i as u8, j as u8, seed];
                    let offset = (j as usize * W as usize + i as usize) * 3;
                    expected[offset..offset + 3].copy_from_slice(&rgb);
                    wire.extend(rgb);
                    wire.push(117);
                }
            }
        }
    }
    wire[2..4].copy_from_slice(&(damage.len() as u16).to_be_bytes());
    (wire, expected, damage)
}

// The macOS parent samples this process's CPU while it is blocked at each boundary.
fn mark() {
    std::io::stdout().write_all(b".").unwrap();
    std::io::stdout().flush().unwrap();
    std::io::stdin().read_exact(&mut [0]).unwrap();
}

fn main() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    for step in [W, 64] {
        let frames: Vec<_> = (0..4).map(|seed| frame(step, seed)).collect();
        macro_rules! run {
            ($decoder:ident) => {{
                let mut reader = $decoder::MessageReader::new();
                let mut fb = Framebuffer::new(W, H);
                for (wire, expected, damage) in &frames {
                    let mut input = &wire[..];
                    mark();
                    let msg = rt.block_on(reader.read(&mut input, (W, H))).unwrap();
                    mark();
                    let applied = reader.apply(&mut fb).unwrap();
                    mark();
                    assert!(matches!(msg, $decoder::ServerMessage::FramebufferUpdate));
                    assert!(input.is_empty() && !applied.resized && applied.damage == *damage);
                    assert_eq!(fb.pixels(), expected);
                }
            }};
        }
        for rep in 0..7 {
            if rep % 2 == 0 {
                run!(decode);
                run!(candidate);
            } else {
                run!(candidate);
                run!(decode);
            }
        }
    }
}
