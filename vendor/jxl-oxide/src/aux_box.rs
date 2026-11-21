//! imago 补丁：JPEG XL 容器里的附加盒子（Exif、XMP、JPEG 重建数据）一律不读。
//!
//! 上游在这里把盒子收集起来，其中 `brob` 盒子要用 brotli 解压，JPEG 重建数据也是 brotli 压缩的。
//! 解压需要 brotli 解码器与它内置的 122 KB 字典，合计约 250 KB。看图只需要码流本身，
//! 所以收到的盒子事件直接丢弃——容器的拆分由 `jxl-bitstream` 完成，不依赖这里。

use jxl_bitstream::ParseEvent;

use crate::Result;

/// 占位：不保存任何盒子。
#[derive(Debug)]
pub struct AuxBoxList;

impl AuxBoxList {
    pub(super) fn new() -> Self {
        Self
    }

    pub(super) fn handle_event(&mut self, _event: ParseEvent) -> Result<()> {
        Ok(())
    }

    pub(super) fn eof(&mut self) -> Result<()> {
        Ok(())
    }
}
