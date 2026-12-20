# Third-party notices

No third-party code is linked into the codec crates: they have no dependencies.

## Algorithms

`paranoid-jpeg` computes the same integers as libjpeg-turbo (its IDCTs, upsampling and colour
conversion), so that its output equals the reference decoder's. The code is our own; the
algorithms are those the Independent JPEG Group implemented in libjpeg, which libjpeg-turbo
continues:

> This software is based in part on the work of the Independent JPEG Group.

## Test fixtures

`crates/png/tests/fixtures/pngsuite/` is PngSuite (2017-07-19) by Willem van Schaik, test data
only, never linked or shipped:

> Permission to use, copy, modify and distribute these images for any purpose and without fee
> is hereby granted.
>
> (c) Willem van Schaik, 1996, 2011
