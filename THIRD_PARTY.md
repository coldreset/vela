# Third-party material

Vela's own code, design and wording are original work. The following material
is not ours and stays under its own licence:

| What | Where | Licence |
|---|---|---|
| JetBrains Mono | `assets/fonts/JetBrainsMono-Regular.ttf` | SIL Open Font License 1.1, as published by JetBrains |
| MiSans (Regular / Medium / Semibold) | **not shipped** — the builder supplies them | Xiaomi's licence: name the font in the software, do not adapt it, do not redistribute the files |
| `libc` (Rust crate) | dependency of `vela-drm` | MIT OR Apache-2.0 |

## Rust dependencies

Vela declares three third-party crates (`tiny-skia`, `fontdue` in `vela-ui`;
`libc` in `vela-drm`). Cargo pulls the rest in transitively, and a built
recovery image redistributes all of them, so their notices apply to binaries as
well. Licences below are the `license` field of each crate's own manifest.

| crate | licence |
|---|---|
| tiny-skia | BSD-3-Clause |
| tiny-skia-path | BSD-3-Clause |
| fontdue | MIT OR Apache-2.0 OR Zlib |
| libc | MIT OR Apache-2.0 |
| ttf-parser | MIT OR Apache-2.0 |
| png | MIT OR Apache-2.0 |
| flate2 | MIT OR Apache-2.0 |
| miniz_oxide | MIT OR Zlib OR Apache-2.0 |
| adler2 | 0BSD OR MIT OR Apache-2.0 |
| simd-adler32 | MIT |
| crc32fast | MIT OR Apache-2.0 |
| fdeflate | MIT OR Apache-2.0 |
| zlib-rs | Zlib |
| foldhash | Zlib |
| hashbrown | MIT OR Apache-2.0 |
| allocator-api2 | MIT OR Apache-2.0 |
| equivalent | Apache-2.0 OR MIT |
| arrayref | BSD-2-Clause |
| arrayvec | MIT OR Apache-2.0 |
| bitflags | MIT/Apache-2.0 |
| bytemuck | Zlib OR Apache-2.0 OR MIT |
| cfg-if | MIT OR Apache-2.0 |
| core_maths | MIT |
| libm | MIT |
| log | MIT OR Apache-2.0 |
| strict-num | MIT |

The BSD and Zlib terms ask for the copyright notice to travel with a
distribution; the built image therefore has to keep this file (or an equivalent
notice list) next to it.

The phone image embeds the font files **unmodified**: this repository does not
ship the CJK faces, and it does not ship a subsetting tool, because the MiSans
licence forbids adapting the font. The interface names the fonts it actually
loaded (Settings → device information → fonts), which is what the licence asks
for. JetBrains Mono is shipped as-is with its licence text next to it.

No third-party recovery, root framework or installer is part of this
repository; anything used for local testing stays outside it.
