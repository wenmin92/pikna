// SPDX-License-Identifier: Apache-2.0

//! **imago 的修改**：本目录是 rar-codec 0.1.11（Apache-2.0，见 `LICENSE-APACHE` 与 `NOTICE`）
//! 的源码副本，改动处都标着 “imago patch”，集中在 `read.rs`：
//!
//! - RAR 4.x 文件头：目录与密码标志的判断改正（原来两者颠倒）、读取 `LHD_LARGE` 的高 32 位尺寸、
//!   带 Unicode 标志的文件名按 UnRAR 的编码解开、非 Unicode 的 OEM 名字原样保留（`Entry::oem_name`）；
//! - 遇到加密头（RAR5 加密头、RAR4 `-hp`）明确报 `Unsupported`；
//! - RAR 4.x 里带 `LONG_BLOCK` 的其他块（注释、恢复记录等）跳过其数据区；
//! - 结尾被截断（缺结束标记、下载一半）时，已完整的条目照常列出；
//! - 拒绝 RAR 2.x、RAR 7.x 的压缩方式，而不是解出乱码；
//! - 无数据的成员（空文件、目录）不再走固实解码；固实解码只缓存最近的输出，并支持回退重来。
//! - RAR5 的字典窗口按“字典大小与整组输出总量取小”分配，超过 1 GiB 报 `Unsupported`，而不是让进程因分配失败而终止；
//! - 新增 `Archive::extract_at(下标)`，免去按条目查找；
//! - 新增 `SolidState`：固实解码器的状态可以从压缩包里取出、再放进重新打开的同一个压缩包，
//!   让调用方在忙完一阵后放掉文件映射（Windows 上被映射的文件删不掉也写不了），而不丢解码进度。
//!
//! 以下是原 crate 的说明。
//!
//! rar-codec: pure-Rust RAR container codec.
//!
//! # Provenance
//!
//! This crate was originally a `rustfmt`-ed port of libarchive's RAR support
//! (`archive_read_support_format_rar{5,}.c`, BSD-2-Clause), and every module
//! has since been rewritten as an independent reimplementation in this
//! repository's sense (`AGENTS.md` §11): the API contract and the algorithm
//! are learned from the upstream source, from RARLAB's published RAR 5.0
//! archive format specification (`https://www.rarlab.com/technote.htm`), and
//! — for the decompression algorithms the technote does not cover — from
//! understanding of the algorithm itself. Then the code is written fresh: no
//! file-level copies, no verbatim pastes.
//!
//! **Modules rewritten** (Apache-2.0, SPDX headers; per-module rows in
//! `scripts/vendored-sources.tsv`): `error`, `vint`, `crc32`, `bitreader`,
//! `huffman`, `read`, `write`, `unpack`, `unpack3`, `ppmd7`. `crc32` keeps
//! the byte-at-a-time definition in-file as the oracle its slice-by-8 fold
//! is tested against. `huffman` caps its primary table at 12 bits with an
//! overflow list for long codes and one peek per symbol, and treats an
//! all-zero length array as a legal empty table (RAR 5.0 sends unused
//! sub-tables that way). `unpack3` and `ppmd7` are the decompression half
//! RARLAB's spec does not cover: rewritten from algorithm understanding and
//! verified end-to-end against goldens extracted by the genuine UnRAR —
//! RAR4 store/normal/best members and PPMd var-H members decode
//! byte-identical. No public algorithm specification exists for that half;
//! LOC PRONOM fmt/411 records the format's transparency as low.
//!
//! **Verification**: `tests/winrar_oracle.rs` compares extraction against
//! SHA-256 goldens produced by genuine `Rar.exe`/`UnRAR.exe` (gated on
//! `RGX_WINRAR_ORACLE` / `RGX_WINRAR_ORACLE_RAR4` / `RGX_UNRAR`; the two
//! matrices cover RAR5 and RAR4 methods, PPMd, solid groups, path
//! encodings, encryption refusal and edge-case sizes) plus a reverse check
//! that genuine UnRAR reads what [`ArchiveBuilder`] writes. The integration
//! tests in `tests/` are the behavioral oracle, written for this crate
//! against the fixtures in `testdata/`; no upstream file remains in the
//! tree, and the BSD 2-Clause terms the original port inherited are kept on
//! the record in the repository's `NOTICE`.
//!
//! Zero dependencies, `#![no_std]` + `alloc`, `#![forbid(unsafe_code)]`.
//!
//! ## Decode
//!
//! Walks the full header structure of RAR4 and RAR5 archives. Extraction
//! supports stored entries, the RAR5 LZ77/Huffman method (version 0,
//! including solid archives and the delta, E8/E8E9 and ARM filters), and
//! the RAR4 LZ77/Huffman method (0x31..=0x35, including solid archives,
//! the standard E8/E8E9, delta, RGB and audio VM filters, and PPMd var-H
//! blocks inside the packed stream), all with CRC-32 verification. RAR5
//! multivolume archives reassemble across volumes via
//! [`Archive::open_multi`]. Encrypted payloads, PPMd filters, arbitrary
//! RAR VM program filters and the RAR 7.x compression algorithm
//! (version 1) are not implemented: the version is read and stored,
//! never consulted, and such a member is handed to the RAR5 decoder.
//!
//! ## Encode
//!
//! Writes valid RAR5 archives using the store method. The RAR5 container
//! layout is publicly documented by RARLAB; writing store-only archives
//! needs no proprietary algorithm.
//!
//! ```
//! use rar_codec::ArchiveBuilder;
//!
//! let mut w = ArchiveBuilder::new();
//! w.add_stored("hello.txt", b"hi there").unwrap();
//! let bytes = w.finish();
//!
//! let arc = rar_codec::Archive::open(&bytes).unwrap();
//! assert_eq!(arc.entries().len(), 1);
//! assert_eq!(arc.entries()[0].name, "hello.txt");
//! assert_eq!(arc.extract(&arc.entries()[0]).unwrap(), b"hi there");
//! ```

#![no_std]
#![forbid(unsafe_code)]

#[cfg(any(test, feature = "std"))]
extern crate std;

extern crate alloc;

mod bitreader;
mod crc32;
mod error;
mod huffman;
mod ppmd7;
mod read;
mod unpack;
mod unpack3;
pub mod vint;
mod write;

pub use crc32::{crc32, update};
pub use error::{Error, Result};
pub use read::{Archive, Entry, EntryKind, Format, SolidState, METHOD_STORE};
pub use write::ArchiveBuilder;
