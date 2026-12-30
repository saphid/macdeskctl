// Read the same list of solid rectangles that the loopback fixture paints.
use peephole::framebuffer::{Framebuffer, Rect};
use peephole::screenshot::{ScreenSpace, render};
use std::io::{self, Write};
use std::time::Instant;

fn main() {
    let mut fb = Framebuffer::new(3456, 2234);
    for line in io::stdin().lines() {
        let row = line.unwrap();
        let mut fields = row.split_whitespace();
        let mut next = || fields.next().unwrap().parse::<u16>().unwrap();
        let rect = Rect::new(next(), next(), next(), next());
        let rgb = std::array::from_fn(|_| u8::try_from(next()).unwrap());
        fb.fill(&rect, rgb).unwrap();
    }
    let space = ScreenSpace::new(fb.width(), fb.height(), 1568);
    let mut png = vec![];
    for i in 0..5 {
        let start = Instant::now();
        let shot = render(&fb, &space, None, 1568).unwrap();
        let elapsed = start.elapsed().as_secs_f64() * 1000.0;
        if i > 0 {
            assert_eq!(png, shot.png);
            eprintln!("{elapsed}");
        }
        png = shot.png;
    }
    io::stdout().write_all(&png).unwrap();
}
