//! GIF 里的注释：注释扩展块（`21 FE`，内容是一串子块）。只顺着块的结构往下走，图像数据一个字节也不解。

use crate::codec::comment;
use crate::i18n::tr;
use crate::meta::{self, Metadata};

/// 图像描述块与注释之外的扩展块都按“一串子块”跳过：长度字节加内容，长度 0 结束。
struct Cursor<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let bytes = self.data.get(self.at..end)?;
        self.at = end;
        Some(bytes)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    /// 跳过颜色表：打包字节的最高位说有没有，低三位 n 说有 2^(n+1) 项、每项三个字节。
    fn color_table(&mut self, packed: u8) -> Option<()> {
        if packed & 0x80 != 0 {
            self.take(3 << ((packed & 7) + 1))?;
        }
        Some(())
    }

    /// 一串子块：把内容拼起来交回（想跳过的调用者丢掉就是）。
    fn sub_blocks(&mut self) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        loop {
            let len = usize::from(self.byte()?);
            if len == 0 {
                return Some(out);
            }
            out.extend_from_slice(self.take(len)?);
        }
    }

    /// 跳过一串子块，不拷贝。
    fn skip_sub_blocks(&mut self) -> Option<()> {
        loop {
            let len = usize::from(self.byte()?);
            if len == 0 {
                return Some(());
            }
            self.take(len)?;
        }
    }
}

/// 文件里的各条注释，按出现的顺序，原始字节。文件有毛病（被截断、块的结构不对）就读到哪算哪。
fn comments(data: &[u8]) -> Vec<Vec<u8>> {
    let mut found = Vec::new();
    let _ = walk(data, &mut found);
    found
}

fn walk(data: &[u8], found: &mut Vec<Vec<u8>>) -> Option<()> {
    let mut cur = Cursor { data, at: 0 };
    if cur.take(3)? != b"GIF" {
        return None;
    }
    cur.take(3)?; // 版本：87a 或 89a
    let screen = cur.take(7)?; // 宽、高、打包字节、背景色下标、宽高比
    cur.color_table(screen[4])?;
    loop {
        match cur.byte()? {
            // 结尾
            0x3B => return Some(()),
            // 扩展块：标签，然后是子块
            0x21 => match cur.byte()? {
                0xFE => found.push(cur.sub_blocks()?),
                _ => cur.skip_sub_blocks()?,
            },
            // 图像：位置与大小（八个字节）、打包字节、局部颜色表、LZW 的最小码长、数据子块
            0x2C => {
                let image = cur.take(9)?;
                cur.color_table(image[8])?;
                cur.byte()?;
                cur.skip_sub_blocks()?;
            }
            _ => return None,
        }
    }
}

/// 文件里的注释当作元数据：每一条（NUL 去掉，坏字节换掉）都进“说明”，合成一条的也交给另存为用。
pub(super) fn metadata(data: &[u8]) -> Metadata {
    let texts: Vec<String> = comments(data)
        .iter()
        .map(|c| String::from_utf8_lossy(c).replace('\0', ""))
        .collect();
    Metadata {
        notes: texts
            .iter()
            .filter_map(|t| meta::note(tr("注释"), t))
            .take(meta::MAX_NOTES)
            .collect(),
        comment: comment::join(texts.iter().map(String::as_str)),
        ..Metadata::default()
    }
}

#[cfg(test)]
mod tests;
