//! 按行带切给多个线程：变换、缩放、滤镜共用。
//!
//! 小图开线程得不偿失，低于 [`PARALLEL_MIN_PIXELS`] 就在当前线程里做。

use std::thread;

/// 小于这个像素数不值得开线程。
const PARALLEL_MIN_PIXELS: usize = 1 << 17;
/// 最多同时用的线程数：再多对内存带宽受限的像素循环没有好处。
const MAX_THREADS: usize = 8;

/// 处理 `pixels` 个像素的活儿该用几个线程。
pub(crate) fn thread_count(pixels: usize) -> usize {
    if pixels < PARALLEL_MIN_PIXELS {
        1
    } else {
        thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(MAX_THREADS)
    }
}

/// 把输出按若干连续的行带交给各线程：`f(第一行的行号, 行带)`。`row_len` 是每行的元素数。
pub(crate) fn bands<T, F>(out: &mut [T], row_len: usize, f: F)
where
    T: Send,
    F: Fn(usize, &mut [T]) + Sync,
{
    if row_len == 0 || out.is_empty() {
        return;
    }
    let rows = out.len() / row_len;
    let threads = thread_count(out.len()).min(rows.max(1));
    if threads <= 1 {
        f(0, out);
        return;
    }
    let per = rows.div_ceil(threads);
    let f = &f;
    thread::scope(|s| {
        for (i, band) in out.chunks_mut(per * row_len).enumerate() {
            s.spawn(move || f(i * per, band));
        }
    });
}

/// 逐行填充：`f(行号, 这一行)`。
pub(crate) fn rows<T, F>(out: &mut [T], row_len: usize, f: F)
where
    T: Send,
    F: Fn(usize, &mut [T]) + Sync,
{
    bands(out, row_len, |y0, band| {
        for (r, line) in band.chunks_mut(row_len).enumerate() {
            f(y0 + r, line);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_is_visited_exactly_once_whatever_the_size() {
        // 小图（单线程）与大图（多线程）、行数比线程数少的瘦长图
        for (w, h) in [(1, 1), (7, 5), (400, 350), (3, 90_000), (90_000, 3)] {
            let mut out = vec![0u32; w * h];
            rows(&mut out, w, |y, line| {
                for v in line.iter_mut() {
                    *v += y as u32 + 1;
                }
            });
            for y in 0..h {
                assert!(
                    out[y * w..(y + 1) * w].iter().all(|&v| v == y as u32 + 1),
                    "{w}×{h} 第 {y} 行"
                );
            }
        }
    }

    #[test]
    fn empty_buffers_are_left_alone() {
        let mut none: Vec<u32> = Vec::new();
        rows(&mut none, 5, |_, _| panic!("不该被调用"));
        rows(&mut none, 0, |_, _| panic!("不该被调用"));
    }
}
