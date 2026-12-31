# 5K framebuffer sanity benchmark

Run `cargo build --release --locked` at the project root for 9829e02 and the candidate in separate clean target directories. Pass their respective `release/deps` directories to `benchmarks/frame/run`. Both builds need the same rustc. No network, credentials or desktop required.

The harness alternates three runs per build. Each prints median elapsed microseconds across nine reads plus paints and 21 full-screen gray fills. It checks every RGB output pixel against expected alternating stripes. It measures the decoder and framebuffer only. It does not measure Screen Sharing login, time in transit, screenshot encoding or agent latency.

On 1 January 2027, the baseline decode medians were 16666, 15780 and 16382 µs. The candidate medians were 4037, 3581 and 3232 µs. Median of medians improved 4.57×. Gray fill improved from 6818 to 637 µs (10.7×). The synthetic image favors packed palettes. Expect smaller gains on photos and mixed desktops.
