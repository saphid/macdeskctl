Before changing the decoder, test whether painting dominates a single synthetic
1933×1081 solid ZRLE update. Expect a separate baseline to spend over 80% of
read + apply CPU in apply, with pixel writes hot in a sampling profile.
If so, repeating each tile's own RGB row should cut median total CPU by at
least 25% with exact pixels and damage. Check fragmented and mixed frames
separately. A mixed slowdown outside run variation would block adoption.

Baseline check before the edit (99128c1, separate 350-repeat solid run):
apply consumed 98.4% of aggregate timed CPU. Darwin sample put 401 of 492
main samples in the inlined hot region. The leading offsets +9604/+9600
in main::main map via otool to strb/sturh in a loop writing four RGB
triples per 12-byte stride, matching Framebuffer::fill.
