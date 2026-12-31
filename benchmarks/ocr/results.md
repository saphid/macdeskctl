# OCR reuse, 1 January 2027

Before is 9829e02. Release builds, sides interleaved, one MCP stdio client per side, a synthetic desktop from `mock.py`. The Mac (M5 Pro) was busy with other work, so its absolute times are noisy. Read the ratios.

## Apple Vision, 3456 x 2234

```
3456x2234 300 Mbps RTT 5 ms load 179.64697265625
find hit, unchanged             before  median    318.0 ms  range 196.6-397.8  n=9 distinct outputs=1 ['a49b0cdf']
find hit, unchanged             after   median      2.4 ms  range 1.5-5.9  n=9 distinct outputs=1 ['a49b0cdf']
                                same outputs, round by round: True
                                ratio 129.9x
find miss, unchanged            before  median    297.2 ms  range 260.7-479.2  n=9 distinct outputs=1 ['97d170e1']
find miss, unchanged            after   median      1.7 ms  range 1.4-3.8  n=9 distinct outputs=1 ['97d170e1']
                                same outputs, round by round: True
                                ratio 172.3x
text, unchanged                 before  median    303.4 ms  range 226.1-560.6  n=9 distinct outputs=1 ['aa41aab9']
text, unchanged                 after   median      2.1 ms  range 1.6-3.8  n=9 distinct outputs=1 ['aa41aab9']
                                same outputs, round by round: True
                                ratio 141.3x
find region, unchanged          before  median     13.2 ms  range 9.6-27.8  n=9 distinct outputs=1 ['a49b0cdf']
find region, unchanged          after   median      0.6 ms  range 0.3-34.8  n=9 distinct outputs=1 ['a49b0cdf']
                                same outputs, round by round: True
                                ratio 23.8x
find after input, same pixels   before  median   1649.3 ms  range 489.1-2525.1  n=9 distinct outputs=1 ['a49b0cdf']
find after input, same pixels   after   median   1303.8 ms  range 187.4-1552.1  n=9 distinct outputs=1 ['a49b0cdf']
                                same outputs, round by round: True
                                ratio 1.3x
find, screen changed            before  median    284.5 ms  range 187.2-508.7  n=9 distinct outputs=1 ['a49b0cdf']
find, screen changed            after   median    315.0 ms  range 264.8-565.9  n=9 distinct outputs=1 ['a49b0cdf']
                                same outputs, round by round: True
                                ratio 0.9x
wait_text 5s, blinking caret  before  worker CPU 2.06 s
wait_text 5s, blinking caret  after   worker CPU 0.28 s
wait_text 5s, blinking caret  after   worker CPU 0.07 s
wait_text 5s, blinking caret  before  worker CPU 2.63 s
worker RSS before 244 MB
worker RSS after 215 MB
```

## Apple Vision, 5120 x 2880, slow link

```
5120x2880 20 Mbps RTT 40 ms load 41.38818359375
find hit, unchanged             before  median    340.5 ms  range 248.5-398.5  n=5 distinct outputs=1 ['a49b0cdf']
find hit, unchanged             after   median      4.2 ms  range 3.2-10.3  n=5 distinct outputs=1 ['a49b0cdf']
                                same outputs, round by round: True
                                ratio 81.5x
find miss, unchanged            before  median    346.3 ms  range 228.8-374.5  n=5 distinct outputs=1 ['97d170e1']
find miss, unchanged            after   median      2.0 ms  range 1.8-3.3  n=5 distinct outputs=1 ['97d170e1']
                                same outputs, round by round: True
                                ratio 169.8x
text, unchanged                 before  median    352.0 ms  range 258.3-425.0  n=5 distinct outputs=5 ['018aac78', '70888d12']
text, unchanged                 after   median      2.5 ms  range 2.1-3.3  n=5 distinct outputs=5 ['018aac78', '70888d12']
                                same outputs, round by round: True
                                ratio 141.5x
find region, unchanged          before  median     11.9 ms  range 11.1-107.5  n=5 distinct outputs=1 ['a49b0cdf']
find region, unchanged          after   median      0.4 ms  range 0.2-23.6  n=5 distinct outputs=1 ['a49b0cdf']
                                same outputs, round by round: True
                                ratio 30.2x
find after input, same pixels   before  median   4757.5 ms  range 2744.6-5196.1  n=5 distinct outputs=1 ['a49b0cdf']
find after input, same pixels   after   median   3989.4 ms  range 2515.4-4223.5  n=5 distinct outputs=1 ['a49b0cdf']
                                same outputs, round by round: True
                                ratio 1.2x
find, screen changed            before  median    264.7 ms  range 186.1-595.6  n=5 distinct outputs=1 ['a49b0cdf']
find, screen changed            after   median    271.3 ms  range 234.6-363.6  n=5 distinct outputs=1 ['a49b0cdf']
                                same outputs, round by round: True
                                ratio 1.0x
wait_text 4s, blinking caret  before  worker CPU 2.12 s
wait_text 4s, blinking caret  after   worker CPU 0.48 s
wait_text 4s, blinking caret  after   worker CPU 0.12 s
wait_text 4s, blinking caret  before  worker CPU 2.41 s
worker RSS before 387 MB
worker RSS after 339 MB
```

## Tesseract 5.5 on x86-64 Linux, 3456 x 2234

```
text, unchanged before  median 5724.0 ms  range 5499.5-5860.9  n=5 lines 327
text, unchanged after   median    3.1 ms  range 2.8-5.7  n=5 lines 327
same outputs True, ratio 1829x
text, screen changed  before 5495 ms, after 6116 ms (one run each)
```

Limiter before: the recognition engine. After: comparing the pixels. A read after input is bound by the full-screen refresh, which this change keeps. A changed screen costs the same as before.

## Independent repeat after adding the 32-entry limit

Three interleaved rounds, release builds, same 3456 × 2234 synthetic fixture, 300 Mbps and 5 ms delay, load 25.6. All six cases had identical output round by round. Median times (ms) were 240.6 → 3.9 for unchanged find, 256.2 → 2.1 for unchanged miss, 300.9 → 3.6 for unchanged text, 11.0 → 0.5 for the unchanged region, 1525.0 → 1346.6 after input, and 284.1 → 322.5 for changed pixels. This repeat supports the unchanged-screen improvement. Changed pixels were slower in this small sample, and post-input refresh still dominates. No real session hit rate has been established.
