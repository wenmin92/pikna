//! GIF：gif 解码；帧在画布上按 disposal 方式合成。

use std::io::Cursor;
use std::num::NonZeroU64;

use ::gif::{ColorOutput, DecodeOptions, DisposalMethod, MemoryLimit};

use super::anim::{check_canvas, Blend, Canvas, Dispose, Sink};
use super::{fail, Decoded, Error, MAX_PIXELS};
use crate::i18n::tr;

mod comments;

/// 单帧缓冲上限：与整张图的像素上限一致（RGBA 每像素 4 字节）。
const FRAME_LIMIT: NonZeroU64 = NonZeroU64::new(MAX_PIXELS as u64 * 4).unwrap();

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let mut opts = DecodeOptions::new();
    opts.set_color_output(ColorOutput::RGBA);
    opts.set_memory_limit(MemoryLimit::Bytes(FRAME_LIMIT));
    let mut dec = opts.read_info(Cursor::new(data)).map_err(fail("GIF"))?;
    let (w, h) = (dec.width() as usize, dec.height() as usize);
    // GIF 没法预先知道是不是动画：按动画的上限一视同仁（静态的 GIF 也不会有这么大）
    check_canvas(w, h)?;
    let mut canvas = Canvas::new(w, h);
    let mut sink = Sink::new();
    loop {
        let frame = match dec.read_next_frame() {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            Err(e) if sink.is_empty() => return Err(fail("GIF")(e)),
            Err(_) => {
                sink.mark_incomplete();
                break;
            }
        };
        let dispose = match frame.dispose {
            DisposalMethod::Background => Dispose::Background,
            DisposalMethod::Previous => Dispose::Previous,
            DisposalMethod::Any | DisposalMethod::Keep => Dispose::Keep,
        };
        let (x, y) = (frame.left as usize, frame.top as usize);
        let (fw, fh) = (frame.width as usize, frame.height as usize);
        canvas.begin(dispose);
        // 透明像素 alpha 为 0，叠加时保留画布原有内容
        canvas.draw(x, y, fw, fh, &frame.buffer, Blend::Over);
        // 延迟单位是 1/100 秒
        let fits = sink.push(canvas.snapshot(), frame.delay as u32 * 10);
        canvas.dispose(x, y, fw, fh, dispose);
        if !fits {
            break;
        }
    }
    let mut decoded = sink
        .finish("GIF")
        .ok_or_else(|| Error::Failed(tr("GIF: 不含任何帧").into()))?;
    decoded.meta = comments::metadata(data);
    Ok(decoded)
}
