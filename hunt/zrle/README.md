# 10WH solid ZRLE paint

A single solid update took 63% less decoder CPU. Fragmented solid updates
also improved. Mixed totals overlapped, so there is no measurable mixed
win here. [Prior claim and separate profile](claim.md) · [Paired runs](paired.csv)

Median [min, max] process CPU ms per 1933×1081 update, seven pairs.
A is 99128c1 and B changes only ZRLE subencoding 1 in the timed path.

| Scene | Rectangles | A read + apply | B read + apply | Median apply A → B |
| --- | ---: | ---: | ---: | ---: |
| Solid tiles | 1 | 1.368 [1.275, 1.440] | 0.501 [0.391, 0.638] | 1.324 → 0.478 |
| Solid tiles | 527 | 2.747 [2.628, 2.929] | 2.150 [1.956, 2.202] | 1.332 → 0.576 |
| Mixed | 1 | 6.257 [5.978, 6.707] | 6.157 [5.755, 6.364] | 1.773 → 1.533 |
| Mixed | 527 | 7.077 [6.890, 8.436] | 7.075 [6.734, 7.679] | 1.828 → 1.636 |

Painting writes 6.27 MB per frame, about 13 GB/s of logical RGB output
at the new single-solid median. The total saving fits within baseline
paint time. Read and inflate alone take 1.553 ms for fragmented solids
and 4.636 ms for single mixed updates on B.

## Method

The hunt decoder fixture ran both modules in one arm64 macOS process
with rustc 1.97.1, opt-level 3, fat LTO, one codegen unit and cached
release dependencies. The installer pins a different nightly compiler.
Load average was about 18 on 18 logical cores with other builds active.
Pairs alternated which side ran first. Each side started with a fresh
reader and framebuffer, warmed once and averaged three changed frames.

Each message covered every pixel once as one rectangle or a 31×17 grid
of rectangles with 13-wide and 57-high edges. Solid colours varied by
frame and tile origin. Mixed tiles cycled through noisy CPIXELs, solids,
two-colour packed palettes, plain runs and indexed runs. The generator
sync-flushed each rectangle on a persistent fast zlib stream. Both sides
received the same bytes.

Timing covers single-thread Tokio block_on of MessageReader::read from
memory through apply including damage. Generation, compression and
validation were outside timing. All 224 frames including warmups passed
complete input consumption, message type, no resize, ordered damage and
byte-for-byte comparison against independently generated RGB. No errors.
This measures synthetic decoder CPU only. Live encoding mix, network,
lock contention and screenshot latency remain unmeasured.
