# Third-party software

Patina is licensed under GPL-3.0-or-later (see `LICENSE`). It uses the following
Rust crates under free licenses compatible with GPL-3.0. For crates with
several licenses ("OR"), the freely selectable alternative applies; for
`Apache-2.0 OR GPL-2.0-only`, Apache-2.0 is chosen.

Three font families are bundled in `assets/fonts` (static TrueType files):

- Inter (UI font; Regular, Medium, SemiBold), version 4.1, Copyright (c) 2016 The Inter
  Project Authors, SIL Open Font License 1.1, see `assets/fonts/LICENSE-Inter.txt`.
- JetBrains Mono (default terminal font; Regular, Bold, Italic, Bold Italic), version 2.304,
  Copyright 2020 The JetBrains Mono Project Authors, SIL Open Font License 1.1, see
  `assets/fonts/LICENSE-JetBrainsMono.txt`.
- DejaVu Sans Mono (selectable terminal font), Bitstream Vera license, see
  `assets/fonts/LICENSE-DejaVu.txt`.

The line icons in `assets/icons/hugeicons` are from Hugeicons Free (`@hugeicons/core-free-icons`
4.5.2), Copyright (c) 2025 Hugeicons, MIT License, see `assets/icons/hugeicons/LICENSE.md`.
Only the icons Patina draws are bundled, as SVG files (written by `ci/hugeicons_svg.py`).

The logo (`assets/logo`) contains the "Patina" wordmark in Space Grotesk SemiBold
(SIL Open Font License 1.1) as outlines; the font itself is not bundled.

| Crate | Version | License |
|-------|---------|--------|
| ab_glyph | 0.2.33 | Apache-2.0 |
| ab_glyph_rasterizer | 0.1.10 | Apache-2.0 |
| adler2 | 2.0.1 | 0BSD OR MIT OR Apache-2.0 |
| aead | 0.5.2 | MIT OR Apache-2.0 |
| aead | 0.6.1 | MIT OR Apache-2.0 |
| aes | 0.9.4 | MIT OR Apache-2.0 |
| aes-gcm-siv | 0.12.1 | MIT OR Apache-2.0 |
| ahash | 0.8.17 | MIT OR Apache-2.0 |
| aho-corasick | 1.1.5 | Unlicense OR MIT |
| alacritty_terminal | 0.26.0 | Apache-2.0 |
| allocator-api2 | 0.2.22 | MIT OR Apache-2.0 |
| anyhow | 1.0.105 | MIT OR Apache-2.0 |
| arbitrary | 1.5.0 | MIT OR Apache-2.0 |
| argon2 | 0.5.3 | MIT OR Apache-2.0 |
| arrayref | 0.3.9 | BSD-2-Clause |
| arrayvec | 0.7.9 | MIT OR Apache-2.0 |
| as-raw-xcb-connection | 1.0.1 | MIT OR Apache-2.0 |
| ash | 0.38.0+1.3.281 | MIT OR Apache-2.0 |
| async-trait | 0.1.92 | MIT OR Apache-2.0 |
| autocfg | 1.5.2 | Apache-2.0 OR MIT |
| aws-lc-rs | 1.20.0 | ISC AND (Apache-2.0 OR ISC) |
| aws-lc-sys | 0.48.0 | ISC AND (Apache-2.0 OR ISC) AND Apache-2.0 AND MIT AND BSD-3-Clause AND (Apache-2.0 OR ISC OR MIT) AND (Apache-2.0 OR ISC OR MIT-0) |
| base64 | 0.22.1 | MIT OR Apache-2.0 |
| base64 | 0.23.1 | MIT OR Apache-2.0 |
| base64ct | 1.8.3 | Apache-2.0 OR MIT |
| bit-set | 0.8.0 | Apache-2.0 OR MIT |
| bit-vec | 0.8.0 | Apache-2.0 OR MIT |
| bitflags | 2.13.2 | MIT OR Apache-2.0 |
| blake2 | 0.10.6 | MIT OR Apache-2.0 |
| block-buffer | 0.10.4 | MIT OR Apache-2.0 |
| block-buffer | 0.12.3 | MIT OR Apache-2.0 |
| block-padding | 0.4.2 | MIT OR Apache-2.0 |
| boringtun | 0.7.1 | BSD-3-Clause |
| bumpalo | 3.20.4 | MIT OR Apache-2.0 |
| bytemuck | 1.25.2 | Zlib OR Apache-2.0 OR MIT |
| bytemuck_derive | 1.12.1 | Zlib OR Apache-2.0 OR MIT |
| byteorder-lite | 0.1.0 | Unlicense OR MIT |
| bytes | 1.12.2 | MIT |
| calloop | 0.13.0 | MIT |
| calloop | 0.14.5 | MIT |
| calloop-wayland-source | 0.3.0 | MIT |
| calloop-wayland-source | 0.4.2 | MIT |
| cbc | 0.2.1 | MIT OR Apache-2.0 |
| cc | 1.15.0 | MIT OR Apache-2.0 |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 |
| cfg_aliases | 0.2.2 | MIT |
| chacha20 | 0.10.2 | MIT OR Apache-2.0 |
| chacha20 | 0.9.1 | Apache-2.0 OR MIT |
| chacha20poly1305 | 0.10.1 | Apache-2.0 OR MIT |
| cipher | 0.4.4 | MIT OR Apache-2.0 |
| cipher | 0.5.3 | MIT OR Apache-2.0 |
| clipboard_wayland | 0.2.2 | Apache-2.0 |
| clipboard_x11 | 0.4.3 | MIT |
| cmake | 0.1.58 | MIT OR Apache-2.0 |
| cmov | 0.5.4 | Apache-2.0 OR MIT |
| cobs | 0.3.0 | MIT OR Apache-2.0 |
| codespan-reporting | 0.12.0 | Apache-2.0 |
| const-oid | 0.10.3 | Apache-2.0 OR MIT |
| core_maths | 0.1.1 | MIT |
| cosmic-text | 0.15.0 | MIT OR Apache-2.0 |
| cpubits | 0.1.1 | MIT OR Apache-2.0 |
| cpufeatures | 0.2.17 | MIT OR Apache-2.0 |
| cpufeatures | 0.3.2 | MIT OR Apache-2.0 |
| cranelift-assembler-x64 | 0.123.25 | Apache-2.0 WITH LLVM-exception |
| cranelift-assembler-x64-meta | 0.123.25 | Apache-2.0 WITH LLVM-exception |
| cranelift-bforest | 0.123.25 | Apache-2.0 WITH LLVM-exception |
| cranelift-bitset | 0.123.25 | Apache-2.0 WITH LLVM-exception |
| cranelift-codegen | 0.123.25 | Apache-2.0 WITH LLVM-exception |
| cranelift-codegen-meta | 0.123.25 | Apache-2.0 WITH LLVM-exception |
| cranelift-codegen-shared | 0.123.25 | Apache-2.0 WITH LLVM-exception |
| cranelift-control | 0.123.25 | Apache-2.0 WITH LLVM-exception |
| cranelift-entity | 0.123.25 | Apache-2.0 WITH LLVM-exception |
| cranelift-frontend | 0.123.25 | Apache-2.0 WITH LLVM-exception |
| cranelift-isle | 0.123.25 | Apache-2.0 WITH LLVM-exception |
| cranelift-native | 0.123.25 | Apache-2.0 WITH LLVM-exception |
| cranelift-srcgen | 0.123.25 | Apache-2.0 WITH LLVM-exception |
| crc32fast | 1.5.6 | MIT OR Apache-2.0 |
| cryoglyph | 0.1.0 | MIT OR Apache-2.0 OR Zlib |
| crypto-common | 0.1.7 | MIT OR Apache-2.0 |
| crypto-common | 0.2.2 | MIT OR Apache-2.0 |
| ctr | 0.10.1 | MIT OR Apache-2.0 |
| ctor | 0.10.1 | Apache-2.0 OR MIT |
| ctutils | 0.4.9 | Apache-2.0 OR MIT |
| cursor-icon | 1.2.0 | MIT OR Apache-2.0 OR Zlib |
| curve25519-dalek | 4.1.4 | BSD-3-Clause |
| curve25519-dalek | 5.1.1 | BSD-3-Clause |
| curve25519-dalek-derive | 0.1.1 | MIT/Apache-2.0 |
| data-encoding | 2.11.1 | MIT |
| der | 0.8.3 | Apache-2.0 OR MIT |
| deranged | 0.5.9 | MIT OR Apache-2.0 |
| digest | 0.10.7 | MIT OR Apache-2.0 |
| digest | 0.11.3 | MIT OR Apache-2.0 |
| dlib | 0.5.3 | MIT |
| document-features | 0.2.12 | MIT OR Apache-2.0 |
| downcast-rs | 1.2.1 | MIT/Apache-2.0 |
| dpi | 0.1.2 | Apache-2.0 AND MIT |
| dunce | 1.0.5 | CC0-1.0 OR MIT-0 OR Apache-2.0 |
| either | 1.19.0 | MIT OR Apache-2.0 |
| endi | 1.1.1 | MIT |
| equivalent | 1.0.3 | Apache-2.0 OR MIT |
| errno | 0.3.15 | MIT OR Apache-2.0 |
| etagere | 0.2.15 | MIT/Apache-2.0 |
| euclid | 0.22.14 | MIT OR Apache-2.0 |
| fastrand | 2.5.0 | Apache-2.0 OR MIT |
| fdeflate | 0.3.7 | MIT OR Apache-2.0 |
| find-msvc-tools | 0.1.18 | MIT OR Apache-2.0 |
| flate2 | 1.1.11 | MIT OR Apache-2.0 |
| float_next_after | 1.0.0 | MIT |
| foldhash | 0.1.5 | Zlib |
| foldhash | 0.2.0 | Zlib |
| font-types | 0.10.1 | MIT OR Apache-2.0 |
| font-types | 0.12.7 | MIT OR Apache-2.0 |
| fontconfig-parser | 0.5.9 | MIT |
| fontdb | 0.23.0 | MIT |
| frodo-kem | 0.2.0 | Apache-2.0 OR MIT |
| futures | 0.3.34 | MIT OR Apache-2.0 |
| futures-channel | 0.3.34 | MIT OR Apache-2.0 |
| futures-core | 0.3.34 | MIT OR Apache-2.0 |
| futures-executor | 0.3.34 | MIT OR Apache-2.0 |
| futures-io | 0.3.34 | MIT OR Apache-2.0 |
| futures-macro | 0.3.34 | MIT OR Apache-2.0 |
| futures-sink | 0.3.34 | MIT OR Apache-2.0 |
| futures-task | 0.3.34 | MIT OR Apache-2.0 |
| futures-util | 0.3.34 | MIT OR Apache-2.0 |
| generic-array | 0.14.7 | MIT |
| gethostname | 1.1.0 | Apache-2.0 |
| getrandom | 0.2.17 | MIT OR Apache-2.0 |
| getrandom | 0.4.4 | MIT OR Apache-2.0 |
| gimli | 0.32.3 | MIT OR Apache-2.0 |
| glam | 0.25.0 | MIT OR Apache-2.0 |
| glow | 0.16.0 | MIT OR Apache-2.0 OR Zlib |
| gpu-alloc | 0.6.2 | MIT OR Apache-2.0 |
| gpu-alloc-types | 0.3.1 | MIT OR Apache-2.0 |
| gpu-descriptor | 0.3.2 | MIT OR Apache-2.0 |
| gpu-descriptor-types | 0.2.0 | MIT OR Apache-2.0 |
| guillotiere | 0.6.2 | MIT/Apache-2.0 |
| half | 2.7.1 | MIT OR Apache-2.0 |
| harfrust | 0.3.2 | MIT |
| hashbrown | 0.15.5 | MIT OR Apache-2.0 |
| hashbrown | 0.16.1 | MIT OR Apache-2.0 |
| hashbrown | 0.17.2 | MIT OR Apache-2.0 |
| heck | 0.5.0 | MIT OR Apache-2.0 |
| hex | 0.4.3 | MIT OR Apache-2.0 |
| hexf-parse | 0.2.1 | CC0-1.0 |
| hkdf | 0.13.0 | MIT OR Apache-2.0 |
| hmac | 0.12.1 | MIT OR Apache-2.0 |
| hmac | 0.13.0 | MIT OR Apache-2.0 |
| home | 0.5.12 | MIT OR Apache-2.0 |
| http | 1.6.0 | MIT OR Apache-2.0 |
| httparse | 1.10.1 | MIT OR Apache-2.0 |
| hybrid-array | 0.4.16 | MIT OR Apache-2.0 |
| iced | 0.14.0 | MIT |
| iced_core | 0.14.0 | MIT |
| iced_debug | 0.14.0 | MIT |
| iced_futures | 0.14.0 | MIT |
| iced_graphics | 0.14.0 | MIT |
| iced_program | 0.14.0 | MIT |
| iced_renderer | 0.14.0 | MIT |
| iced_runtime | 0.14.0 | MIT |
| iced_tiny_skia | 0.14.1 | MIT |
| iced_wgpu | 0.14.0 | MIT |
| iced_widget | 0.14.2 | MIT |
| iced_winit | 0.14.1 | MIT |
| image | 0.25.10 | MIT OR Apache-2.0 |
| indexmap | 2.15.0 | Apache-2.0 OR MIT |
| inout | 0.1.4 | MIT OR Apache-2.0 |
| inout | 0.2.6 | MIT OR Apache-2.0 |
| ip_network | 0.4.1 | BSD-2-Clause |
| ip_network_table | 0.2.0 | BSD-2-Clause |
| ip_network_table-deps-treebitmap | 0.5.0 | MIT |
| itertools | 0.14.0 | MIT OR Apache-2.0 |
| itoa | 1.0.19 | MIT OR Apache-2.0 |
| jobserver | 0.1.36 | MIT OR Apache-2.0 |
| kamadak-exif | 0.6.2 | BSD-2-Clause |
| keccak | 0.2.4 | Apache-2.0 OR MIT |
| kem | 0.3.0 | Apache-2.0 OR MIT |
| khronos-egl | 6.0.0 | MIT/Apache-2.0 |
| kurbo | 0.10.4 | MIT OR Apache-2.0 |
| leb128fmt | 0.1.0 | MIT OR Apache-2.0 |
| libc | 0.2.192 | MIT OR Apache-2.0 |
| libcrux-chacha20poly1305 | 0.0.12 | Apache-2.0 |
| libcrux-curve25519 | 0.0.11 | Apache-2.0 |
| libcrux-ed25519 | 0.0.12 | Apache-2.0 |
| libcrux-hacl-rs | 0.0.8 | Apache-2.0 |
| libcrux-hkdf | 0.0.11 | Apache-2.0 |
| libcrux-hmac | 0.0.11 | Apache-2.0 |
| libcrux-intrinsics | 0.0.11 | Apache-2.0 |
| libcrux-macros | 0.0.5 | Apache-2.0 |
| libcrux-ml-dsa | 0.0.13 | Apache-2.0 |
| libcrux-ml-kem | 0.0.13 | Apache-2.0 |
| libcrux-platform | 0.0.5 | Apache-2.0 |
| libcrux-poly1305 | 0.0.9 | Apache-2.0 |
| libcrux-secrets | 0.0.9 | Apache-2.0 |
| libcrux-sha2 | 0.0.11 | Apache-2.0 |
| libcrux-sha3 | 0.0.13 | Apache-2.0 |
| libcrux-traits | 0.0.11 | Apache-2.0 |
| libloading | 0.8.9 | ISC |
| libm | 0.2.16 | MIT |
| lilt | 0.8.2 | MIT |
| linebender_resource_handle | 0.1.1 | Apache-2.0 OR MIT |
| linux-raw-sys | 0.12.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| linux-raw-sys | 0.4.15 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| litrs | 1.1.0 | MIT OR Apache-2.0 |
| lock_api | 0.4.14 | MIT OR Apache-2.0 |
| log | 0.4.35 | MIT OR Apache-2.0 |
| lru | 0.16.4 | MIT |
| lyon | 1.0.19 | MIT OR Apache-2.0 |
| lyon_algorithms | 1.0.22 | MIT OR Apache-2.0 |
| lyon_geom | 1.0.20 | MIT OR Apache-2.0 |
| lyon_path | 1.0.19 | MIT OR Apache-2.0 |
| lyon_tessellation | 1.0.23 | MIT OR Apache-2.0 |
| memchr | 2.8.4 | Unlicense OR MIT |
| memfd | 0.6.6 | MIT OR Apache-2.0 |
| memmap2 | 0.9.12 | MIT OR Apache-2.0 |
| minisign-verify | 0.3.2 | MIT |
| miniz_oxide | 0.8.9 | MIT OR Zlib OR Apache-2.0 |
| miniz_oxide | 0.9.1 | MIT OR Zlib OR Apache-2.0 |
| mio | 1.2.6 | MIT |
| moxcms | 0.8.2 | BSD-3-Clause OR Apache-2.0 |
| mutate_once | 0.1.2 | BSD-2-Clause |
| naga | 27.0.3 | MIT OR Apache-2.0 |
| nix | 0.31.4 | MIT |
| num | 0.4.3 | MIT OR Apache-2.0 |
| num-bigint | 0.4.8 | MIT OR Apache-2.0 |
| num-complex | 0.4.6 | MIT OR Apache-2.0 |
| num-conv | 0.2.2 | MIT OR Apache-2.0 |
| num-integer | 0.1.47 | MIT OR Apache-2.0 |
| num-iter | 0.1.46 | MIT OR Apache-2.0 |
| num-rational | 0.4.2 | MIT OR Apache-2.0 |
| num-traits | 0.2.19 | MIT OR Apache-2.0 |
| object | 0.37.3 | Apache-2.0 OR MIT |
| once_cell | 1.21.4 | MIT OR Apache-2.0 |
| opaque-debug | 0.3.1 | MIT OR Apache-2.0 |
| ordered-float | 5.5.1 | MIT |
| ordered-stream | 0.2.1 | MIT OR Apache-2.0 |
| owned_ttf_parser | 0.25.3 | Apache-2.0 |
| parking_lot | 0.12.5 | MIT OR Apache-2.0 |
| parking_lot_core | 0.9.12 | MIT OR Apache-2.0 |
| password-hash | 0.5.0 | MIT OR Apache-2.0 |
| patina-link | 2.2.0 | GPL-3.0-or-later |
| patina-relay | 2.2.0 | GPL-3.0-or-later |
| percent-encoding | 2.3.2 | MIT OR Apache-2.0 |
| pin-project-lite | 0.2.19 | Apache-2.0 OR MIT |
| pkcs8 | 0.11.0 | Apache-2.0 OR MIT |
| pkg-config | 0.3.34 | MIT OR Apache-2.0 |
| png | 0.18.1 | MIT OR Apache-2.0 |
| polling | 3.12.0 | Apache-2.0 OR MIT |
| poly1305 | 0.8.0 | Apache-2.0 OR MIT |
| polyval | 0.7.3 | Apache-2.0 OR MIT |
| portable-atomic | 1.15.0 | Apache-2.0 OR MIT |
| postcard | 1.2.0 | MIT OR Apache-2.0 |
| powerfmt | 0.2.1 | MIT OR Apache-2.0 |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 |
| profiling | 1.0.18 | MIT OR Apache-2.0 |
| pulley-interpreter | 36.0.25 | Apache-2.0 WITH LLVM-exception |
| pulley-macros | 36.0.25 | Apache-2.0 WITH LLVM-exception |
| pxfm | 0.2.2 | BSD-3-Clause OR Apache-2.0 |
| qrcode | 0.14.1 | MIT OR Apache-2.0 |
| quick-xml | 0.41.0 | MIT |
| quote | 1.0.47 | MIT OR Apache-2.0 |
| rand | 0.10.5 | MIT OR Apache-2.0 |
| rand_core | 0.10.1 | MIT OR Apache-2.0 |
| rand_core | 0.6.4 | MIT OR Apache-2.0 |
| rangemap | 1.10.0 | MIT/Apache-2.0 |
| raw-window-handle | 0.6.2 | MIT OR Apache-2.0 OR Zlib |
| rcgen | 0.14.12 | MIT OR Apache-2.0 |
| read-fonts | 0.35.0 | MIT OR Apache-2.0 |
| read-fonts | 0.47.0 | MIT OR Apache-2.0 |
| regalloc2 | 0.12.2 | Apache-2.0 WITH LLVM-exception |
| regex-automata | 0.4.19 | MIT OR Apache-2.0 |
| regex-syntax | 0.8.12 | MIT OR Apache-2.0 |
| renderdoc-sys | 1.1.0 | MIT OR Apache-2.0 |
| ring | 0.17.14 | Apache-2.0 AND ISC |
| roxmltree | 0.21.3 | MIT OR Apache-2.0 |
| rustc-hash | 1.1.0 | Apache-2.0/MIT |
| rustc-hash | 2.1.5 | Apache-2.0 OR MIT |
| rustc_version | 0.4.1 | MIT OR Apache-2.0 |
| rustix | 0.38.44 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| rustix | 1.1.6 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| rustix-openpty | 0.2.0 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| rustls | 0.23.49 | Apache-2.0 OR ISC OR MIT |
| rustls-pki-types | 1.16.0 | MIT OR Apache-2.0 |
| rustls-webpki | 0.103.17 | ISC |
| scoped-tls | 1.0.1 | MIT/Apache-2.0 |
| scopeguard | 1.2.0 | MIT OR Apache-2.0 |
| sctk-adwaita | 0.10.1 | MIT |
| secret-service | 6.0.0 | MIT OR Apache-2.0 |
| self_cell | 1.3.0 | Apache-2.0 OR GPL-2.0-only |
| semver | 1.0.28 | MIT OR Apache-2.0 |
| serde | 1.0.230 | MIT OR Apache-2.0 |
| serde_core | 1.0.230 | MIT OR Apache-2.0 |
| serde_derive | 1.0.230 | MIT OR Apache-2.0 |
| serde_json | 1.0.157 | MIT OR Apache-2.0 |
| serde_repr | 0.1.21 | MIT OR Apache-2.0 |
| serde_spanned | 1.1.3 | MIT OR Apache-2.0 |
| sha1 | 0.11.0 | MIT OR Apache-2.0 |
| sha2 | 0.11.3 | MIT OR Apache-2.0 |
| sha3 | 0.12.0 | MIT OR Apache-2.0 |
| shake | 0.1.0 | MIT OR Apache-2.0 |
| shlex | 2.0.1 | MIT OR Apache-2.0 |
| signal-hook | 0.4.6 | MIT OR Apache-2.0 |
| signal-hook-registry | 1.4.9 | MIT OR Apache-2.0 |
| signature | 3.0.0 | Apache-2.0 OR MIT |
| simd-adler32 | 0.3.10 | MIT |
| skrifa | 0.37.0 | MIT OR Apache-2.0 |
| skrifa | 0.50.0 | MIT OR Apache-2.0 |
| slab | 0.4.12 | MIT |
| slh-dsa | 0.2.0 | Apache-2.0 OR MIT |
| slotmap | 1.1.1 | Zlib |
| smallvec | 1.16.7 | MIT OR Apache-2.0 |
| smithay-client-toolkit | 0.19.2 | MIT |
| smithay-client-toolkit | 0.20.0 | MIT |
| smithay-clipboard | 0.7.3 | MIT |
| smol_str | 0.2.2 | MIT OR Apache-2.0 |
| socket2 | 0.6.7 | MIT OR Apache-2.0 |
| softbuffer | 0.4.8 | MIT OR Apache-2.0 |
| spirv | 0.3.0+sdk-1.3.268.0 | Apache-2.0 |
| spki | 0.8.1 | Apache-2.0 OR MIT |
| sponge-cursor | 0.1.0 | MIT OR Apache-2.0 |
| stable_deref_trait | 1.2.1 | MIT OR Apache-2.0 |
| static_assertions | 1.1.0 | MIT OR Apache-2.0 |
| strict-num | 0.1.1 | MIT |
| subtle | 2.6.1 | BSD-3-Clause |
| svg_fmt | 0.4.5 | MIT/Apache-2.0 |
| swash | 0.2.11 | Apache-2.0 OR MIT |
| syn | 2.0.119 | MIT OR Apache-2.0 |
| syn | 3.0.10 | MIT OR Apache-2.0 |
| synstructure | 0.14.0 | MIT |
| sys-locale | 0.3.2 | MIT OR Apache-2.0 |
| target-lexicon | 0.13.6 | Apache-2.0 WITH LLVM-exception |
| termcolor | 1.4.1 | Unlicense OR MIT |
| thiserror | 1.0.69 | MIT OR Apache-2.0 |
| thiserror | 2.0.21 | MIT OR Apache-2.0 |
| thiserror-impl | 1.0.69 | MIT OR Apache-2.0 |
| thiserror-impl | 2.0.21 | MIT OR Apache-2.0 |
| time | 0.3.55 | MIT OR Apache-2.0 |
| time-core | 0.1.9 | MIT OR Apache-2.0 |
| tiny-skia | 0.11.4 | BSD-3-Clause |
| tiny-skia-path | 0.11.4 | BSD-3-Clause |
| tiny-xlib | 0.2.5 | MIT OR Apache-2.0 OR Zlib |
| tinyvec | 1.13.3 | Zlib OR Apache-2.0 OR MIT |
| tokio | 1.55.1 | MIT |
| tokio-macros | 2.7.2 | MIT |
| tokio-rustls | 0.26.6 | MIT OR Apache-2.0 |
| tokio-tungstenite | 0.30.0 | MIT |
| toml | 1.2.3+spec-1.1.0 | MIT OR Apache-2.0 |
| toml_datetime | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 |
| toml_parser | 1.1.7+spec-1.1.0 | MIT OR Apache-2.0 |
| tracing | 0.1.45 | MIT |
| tracing-attributes | 0.1.32 | MIT |
| tracing-core | 0.1.37 | MIT |
| ttf-parser | 0.25.1 | MIT OR Apache-2.0 |
| tungstenite | 0.30.0 | MIT OR Apache-2.0 |
| typenum | 1.20.1 | MIT OR Apache-2.0 |
| unicode-bidi | 0.3.18 | MIT OR Apache-2.0 |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| unicode-linebreak | 0.1.5 | Apache-2.0 |
| unicode-script | 0.5.9 | MIT OR Apache-2.0 |
| unicode-segmentation | 1.14.0 | MIT OR Apache-2.0 |
| unicode-width | 0.2.3 | MIT OR Apache-2.0 |
| universal-hash | 0.5.1 | MIT OR Apache-2.0 |
| universal-hash | 0.6.1 | MIT OR Apache-2.0 |
| untrusted | 0.9.0 | ISC |
| ureq | 3.6.0 | MIT OR Apache-2.0 |
| ureq-proto | 0.7.2 | MIT OR Apache-2.0 |
| utf8-zero | 0.8.1 | MIT OR Apache-2.0 |
| uuid | 1.30.0 | Apache-2.0 OR MIT |
| version_check | 0.9.5 | MIT/Apache-2.0 |
| vte | 0.15.0 | Apache-2.0 OR MIT |
| wasm-encoder | 0.236.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| wasmparser | 0.236.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| wasmprinter | 0.236.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| wasmtime | 36.0.25 | Apache-2.0 WITH LLVM-exception |
| wasmtime-environ | 36.0.25 | Apache-2.0 WITH LLVM-exception |
| wasmtime-internal-asm-macros | 36.0.25 | Apache-2.0 WITH LLVM-exception |
| wasmtime-internal-cranelift | 36.0.25 | Apache-2.0 WITH LLVM-exception |
| wasmtime-internal-jit-icache-coherence | 36.0.25 | Apache-2.0 WITH LLVM-exception |
| wasmtime-internal-math | 36.0.25 | Apache-2.0 WITH LLVM-exception |
| wasmtime-internal-slab | 36.0.25 | Apache-2.0 WITH LLVM-exception |
| wasmtime-internal-unwinder | 36.0.25 | Apache-2.0 WITH LLVM-exception |
| wasmtime-internal-versioned-export-macros | 36.0.25 | Apache-2.0 WITH LLVM-exception |
| wayland-backend | 0.3.17 | MIT |
| wayland-client | 0.31.15 | MIT |
| wayland-csd-frame | 0.3.0 | MIT |
| wayland-cursor | 0.31.14 | MIT |
| wayland-protocols | 0.32.13 | MIT |
| wayland-protocols-experimental | 20250721.0.1 | MIT |
| wayland-protocols-misc | 0.3.12 | MIT |
| wayland-protocols-plasma | 0.3.12 | MIT |
| wayland-protocols-wlr | 0.3.12 | MIT |
| wayland-scanner | 0.31.11 | MIT |
| wayland-sys | 0.31.11 | MIT |
| web-time | 1.1.0 | MIT OR Apache-2.0 |
| webpki-roots | 1.0.12 | CDLA-Permissive-2.0 |
| wgpu | 27.0.1 | MIT OR Apache-2.0 |
| wgpu-core | 27.0.3 | MIT OR Apache-2.0 |
| wgpu-core-deps-windows-linux-android | 27.0.0 | MIT OR Apache-2.0 |
| wgpu-hal | 27.0.4 | MIT OR Apache-2.0 |
| wgpu-types | 27.0.1 | MIT OR Apache-2.0 |
| window_clipboard | 0.5.1 | MIT |
| winit | 0.30.13 | Apache-2.0 |
| winnow | 1.0.5 | MIT |
| x11-dl | 2.21.0 | MIT |
| x11rb | 0.13.2 | MIT OR Apache-2.0 |
| x11rb-protocol | 0.13.2 | MIT OR Apache-2.0 |
| x25519-dalek | 2.0.1 | BSD-3-Clause |
| xcursor | 0.3.12 | MIT |
| xkbcommon-dl | 0.4.2 | MIT |
| xkeysym | 0.2.1 | MIT OR Apache-2.0 OR Zlib |
| yasna | 0.6.0 | MIT OR Apache-2.0 |
| yazi | 0.2.2 | Apache-2.0 OR MIT |
| yoke | 0.8.4 | Unicode-3.0 |
| yoke-derive | 0.8.4 | Unicode-3.0 |
| zbus | 6.12.0 | MIT |
| zbus_macros | 6.12.0 | MIT |
| zbus_utils | 6.3.0 | MIT |
| zcheapstr | 1.4.0 | MIT |
| zeno | 0.3.3 | Apache-2.0 OR MIT |
| zerocopy | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT |
| zerocopy-derive | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT |
| zerofrom | 0.1.8 | Unicode-3.0 |
| zerofrom-derive | 0.1.8 | Unicode-3.0 |
| zeroize | 1.9.2 | Apache-2.0 OR MIT |
| zeroize_derive | 1.5.0 | Apache-2.0 OR MIT |
| zmij | 1.0.23 | MIT |
| zocket | 0.3.0 | MIT |
| zruntime | 0.2.5 | MIT |
| zruntime | 0.3.1 | MIT |

## Plugin documentation (website)

The plugin documentation at https://chrweiss123.github.io/patina/docs/plugins/ is not part
of the packages. It is built with mdBook 0.5.4 and rustdoc, which add these files of their
own to the pages:

- mdBook's scripts, styles and favicon (MPL-2.0), including its syntax highlighting themes;
  each theme names the theme it is based on in its header.
- highlight.js 10.1.1, Copyright (c) 2006-2020 Ivan Sagalaev, BSD-3-Clause.
- clipboard.js 2.0.4, Copyright Zeno Rocha, MIT.
- elasticlunr 0.9.5, Copyright (C) 2017 Oliver Nightingale and Wei Song, MIT.
- mark.js 8.11.1, Copyright (c) 2014-2018 Julian Kühnel, MIT.
- Icons of Font Awesome Free 6.2.0 as inline SVG, Copyright 2022 Fonticons, Inc., CC BY 4.0.
- The fonts Open Sans (Apache-2.0) and Source Code Pro (SIL Open Font License 1.1), with
  their license files in `fonts/`.
- In the API reference (`api/`, made by rustdoc): rustdoc's scripts and styles
  (MIT OR Apache-2.0), normalize.css (MIT) and the fonts Fira Sans, Source Code Pro,
  Source Serif 4 and Nanum Barun Gothic (SIL Open Font License 1.1), with their notices in
  `api/static.files/`.
