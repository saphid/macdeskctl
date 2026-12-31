use peephole::{framebuffer::Framebuffer, rfb::MessageReader};
use std::{hint::black_box, time::Instant};
fn main() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let bytes = std::fs::read(std::env::args().nth(1).unwrap()).unwrap();
    let mut fb = Framebuffer::new(5120, 2880);
    let mut samples = Vec::new();
    for _ in 0..9 {
        let mut r = MessageReader::new();
        let start = Instant::now();
        rt.block_on(r.read(&mut &bytes[..], (5120, 2880))).unwrap();
        r.apply(&mut fb).unwrap();
        black_box(fb.pixels());
        samples.push(start.elapsed().as_micros());
    }
    for (idx, pix) in fb.pixels().chunks_exact(3).enumerate() {
        assert_eq!(
            pix,
            if idx % 2 == 0 {
                &[255, 0, 0]
            } else {
                &[0, 0, 255]
            }
        );
    }
    let mut fills = vec![];
    for n in 0..21 {
        let start = Instant::now();
        fb.fill(&fb.bounds(), [n; 3]).unwrap();
        black_box(fb.pixels());
        fills.push(start.elapsed().as_micros());
    }
    fills.sort();
    samples.sort();
    println!("decode_us {} gray_fill_us {}", samples[4], fills[10]);
}
