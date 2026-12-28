# meshdec

Unpacks the mesh data in *Tears of the Kingdom* models (`.bfres.mc`) and cave chunks (`.chunk`).

It reads one packed section from standard input and writes the plain buffers to standard output. For models the section starts at `FMSH`, and the indices come before the vertices. For chunks it is the whole file, and the vertices come first. Errors go to standard error with exit code 1.

    meshdec < section.bin > buffers.bin

Starting a program for every mesh is slow, so `--stream` keeps it running. It then reads a length (32 bits, little endian) and the section, and answers with a byte that is 1 if it worked, a length and the buffers, again and again until the input ends. `--version` tells whether a build can do that.

Build it with `cargo build --release` in this folder.

## Where it comes from

This is a Rust rewrite of [MeshCodec](https://github.com/dt-12345/MeshCodec) by dt-12345 and is therefore a separate program under the [GPL-2.0](LICENSE). Purah Studio only starts it and exchanges data with it.

Parts of the index and vertex decoding are based on [meshoptimizer](https://github.com/zeux/meshoptimizer) by Arseny Kapoulkine:

    MIT License

    Copyright (c) 2016-2025 Arseny Kapoulkine

    Permission is hereby granted, free of charge, to any person obtaining a copy
    of this software and associated documentation files (the "Software"), to deal
    in the Software without restriction, including without limitation the rights
    to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
    copies of the Software, and to permit persons to whom the Software is
    furnished to do so, subject to the following conditions:

    The above copyright notice and this permission notice shall be included in all
    copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
    IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
    FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
    AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
    LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
    OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
    SOFTWARE.
