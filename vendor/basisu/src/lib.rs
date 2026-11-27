//! Basis Universal（`.ktx2` 与 `.basis`）转码器：只做 ETC1S 与 UASTC LDR 到 RGBA8。
//!
//! 这是 basisu 0.1.0（<https://github.com/marcogomez/basisu>，Apache-2.0）的精简版：
//! 那份是把 Basis Universal 官方转码器逐字节对齐地移植成纯 Rust，能转到二十一种 GPU 格式；
//! 看图软件只要像素，所以这里只留下 RGBA8 这一条路，其余的目标格式、HDR、XUASTC、视频状态
//! 与内部查找表（编进去约 0.9 MiB）都去掉了。留下来的解码代码（ETC1S 的码本与切片解码、
//! UASTC 的块解包）与上游一致；容器的解析重写成了全程做越界与溢出检查的版本，
//! 文件损坏时得到 [`Error`] 而不是 panic。改了什么见 README.md。
//!
//! ```ignore
//! let texture = basisu::Texture::from_ktx2(&bytes, inflate)?;
//! let rgba = texture.rgba(0, 0, 0)?; // 最大一级的第一张图
//! ```

#![forbid(unsafe_code)]

mod basislz;
mod bitreader;
mod color;
mod etc;
mod texture;
mod uastc;

pub use texture::{is_basis, Codec, Compression, Error, Inflate, Texture};
