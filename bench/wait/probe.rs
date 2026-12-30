#[path = "../../vendor/peephole/src/base.rs"]
mod base;
#[path = "../../vendor/peephole/src/framebuffer.rs"]
mod framebuffer;
use framebuffer::{Framebuffer, Rect};
use std::{hint::black_box, time::Instant};
fn original(f: &Framebuffer, a: Rect, b: &mut Vec<u8>) -> bool {
    if f.matches(&a, b) {
        false
    } else {
        *b = f.crop(&a).unwrap_or_default();
        true
    }
}
fn check() {
    for a in [Rect::new(0, 0, 16, 12), Rect::new(5, 2, 7, 8)] {
        let mut f = Framebuffer::new(16, 12);
        let mut b = f.crop(&a).unwrap();
        let mut r = b.clone();
        for i in 0..512u16 {
            let d = Rect::new(i % 13, i / 13 % 10, 4, 3);
            f.fill(&d, [i as u8, 1, 2]).unwrap();
            if i % 5 == 0 {
                f.copy_rect(0, 0, &d).unwrap()
            }
            for _ in 0..2 {
                assert_eq!(original(&f, a, &mut r), f.update_crop(a, &mut b, Some(d)));
                assert_eq!(r, b);
            }
        }
        let saved = f.clone();
        f.fill(&a, [42; 3]).unwrap();
        f = saved;
        for frame in [
            f,
            Framebuffer::new(16, 12),
            Framebuffer::new(1, 1),
            Framebuffer::new(1, 1),
            Framebuffer::new(16, 12),
        ] {
            assert_eq!(original(&frame, a, &mut r), frame.update_crop(a, &mut b, None));
            assert_eq!(r, b);
        }
    }
}
fn main() {
    check();
    println!("2058 reference comparisons passed");
    let mut f = Framebuffer::new(3456, 2234);
    let a = f.bounds();
    for (size, top) in [(128, true), (128, false), (512, false), (2048, false)] {
        let d = if top { Rect::new(0, 0, size, size) } else { Rect::new(a.width - size, a.height - size, size, size) };
        for rep in 0..8 {
            for fast in 0..3 {
                f.fill(&a, [0, 20, 60]).unwrap();
                let t = Instant::now();
                let mut b = f.crop(&a).unwrap();
                let initial = t.elapsed();
                let mut work = std::time::Duration::ZERO;
                for (step, i) in (1..=20).chain([20]).enumerate() {
                    f.fill(&d, [i, 20, 60]).unwrap();
                    let t = Instant::now();
                    let changed = if fast != 0 {
                        black_box(&f).update_crop(a, &mut b, Some(black_box(if fast == 1 { a } else { d })))
                    } else {
                        original(black_box(&f), a, &mut b)
                    };
                    work += t.elapsed();
                    black_box(&b);
                    assert_eq!(changed, step < 20);
                }
                assert_eq!(b, f.pixels());
                println!(
                    "{size} {top} {rep} {fast} {} {} {}",
                    initial.as_nanos(),
                    work.as_nanos(),
                    (initial + work).as_nanos()
                );
            }
        }
    }
}
