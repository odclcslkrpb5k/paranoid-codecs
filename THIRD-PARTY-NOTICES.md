# Third-party notices

No third-party code is linked into the codec crates: they have no dependencies.

## Algorithms

`paranoid-jpeg` computes the same integers as libjpeg-turbo (its IDCTs, upsampling and colour
conversion), so that its output equals the reference decoder's. The code is our own; the
algorithms are those the Independent JPEG Group implemented in libjpeg, which libjpeg-turbo
continues:

> This software is based in part on the work of the Independent JPEG Group.

`paranoid-jxl` follows libjxl's way of computing, and its tables are libjxl's (docs/provenance.md):

> Copyright (c) the JPEG XL Project Authors.
> All rights reserved.
>
> Redistribution and use in source and binary forms, with or without
> modification, are permitted provided that the following conditions are met:
>
> 1. Redistributions of source code must retain the above copyright notice, this
>    list of conditions and the following disclaimer.
>
> 2. Redistributions in binary form must reproduce the above copyright notice,
>    this list of conditions and the following disclaimer in the documentation
>    and/or other materials provided with the distribution.
>
> 3. Neither the name of the copyright holder nor the names of its
>    contributors may be used to endorse or promote products derived from
>    this software without specific prior written permission.
>
> THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
> AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
> IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
> DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
> FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
> DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
> SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
> CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
> OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
> OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

## Test fixtures

`crates/png/tests/fixtures/pngsuite/` is PngSuite (2017-07-19) by Willem van Schaik, test data
only, never linked or shipped:

> Permission to use, copy, modify and distribute these images for any purpose and without fee
> is hereby granted.
>
> (c) Willem van Schaik, 1996, 2011
