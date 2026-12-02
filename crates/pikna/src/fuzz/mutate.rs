//! 变异：把一份样本变成一大批坏数据——截断、给文件头逐位翻转、改成宽高与长度常见的坏值、
//! 盖上一段、拼接，文本格式再带词典（见 [`mutate`]）——一份一份交给调用方。
//! 变异是确定的：伪随机数用固定的种子（见 [`Rng`]），出了问题能原样重现。

/// “文件头”的长度：这一段里的每个字节都单独翻位试一遍（宽高、长度、偏移、标志位都在这里）。
const HEADER: usize = 160;
/// 每个样本每一轮的随机变异次数。
const RANDOM_BYTES: usize = 300;
const STOMPS: usize = 300;
const BURSTS: usize = 100;
const FILLS: usize = 100;
const SPLICES: usize = 60;
const APPENDS: usize = 10;
/// 词典变异（见 [`mutate`]）每一轮的次数；每次插一遍、盖一遍，各产生一份数据。
pub(super) const WORDS: usize = 200;

/// 宽高、长度、偏移这类字段常见的坏值。
const EDGE_VALUES: [u32; 12] = [
    0,
    1,
    2,
    0x7F,
    0x80,
    0xFF,
    0x7FFF,
    0x8000,
    0xFFFF,
    0x7FFF_FFFF,
    0x8000_0000,
    0xFFFF_FFFF,
];

/// 确定性的伪随机数（xorshift64*）：测试要可重复。
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// `0..n` 里的一个数；`n` 不能是 0。
    pub(crate) fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// 对样本做了什么（出问题时用 `Debug` 写进报告；字段除此之外没有别的读者）。
#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub(crate) enum Edit {
    /// 没动：原样本。
    Original,
    Cut {
        at: usize,
    },
    Flip {
        at: usize,
        mask: u8,
    },
    Set {
        at: usize,
        value: u8,
    },
    Stomp {
        at: usize,
        width: usize,
        value: u32,
        big_endian: bool,
    },
    Burst {
        at: usize,
        count: usize,
    },
    Fill {
        at: usize,
        count: usize,
        value: u8,
    },
    Insert {
        from: usize,
        count: usize,
        to: usize,
    },
    Remove {
        at: usize,
        count: usize,
    },
    Append {
        count: usize,
    },
    /// 词典里的第 `word` 个片段，插在 `at` 之前（`over` 为假），或盖在 `at` 起的同样长度上。
    Word {
        at: usize,
        word: usize,
        over: bool,
    },
}

/// 一个整数按宽度（2 或 4 字节）与字节序写成字节。
fn int_bytes(value: u32, width: usize, big_endian: bool) -> Vec<u8> {
    let all = if big_endian {
        value.to_be_bytes()
    } else {
        value.to_le_bytes()
    };
    if width == 2 {
        // 取低 16 位：大端在后两个字节，小端在前两个
        if big_endian {
            all[2..].to_vec()
        } else {
            all[..2].to_vec()
        }
    } else {
        all.to_vec()
    }
}

/// 把 `original` 变出一大批坏数据，一份一份交给 `visit`。
///
/// `thin` 是“稀疏程度”：1 为全量；检查一份数据本身就很慢的样本用更大的数，各类变异都只取 1/`thin`。
/// `fixed` 为真时才做那几批每一轮都一模一样的变异（逐个长度截断、文件头逐位翻转），多轮时只在头一轮做。
/// `words` 是词典：文本格式里有分量的片段（引号、括号、转义、多字节字符……）；给了才会多做一批
/// “把词典里的片段插进去或盖上去”的变异——随机改字节很难凑出一个完整的 `"""`，二进制格式不需要它。
pub(crate) fn mutate(
    original: &[u8],
    rng: &mut Rng,
    thin: usize,
    fixed: bool,
    words: &[&[u8]],
    visit: &mut dyn FnMut(Edit, &[u8]),
) {
    let len = original.len();
    if len == 0 {
        return;
    }
    let share = |count: usize| (count / thin).max(1);
    let mut buf = original.to_vec();
    if fixed {
        // 截断：开头的每个长度都试，往后等距取样，再加上“只差最后一个字节”
        let head = len.min(64);
        let stride = (len / 150).max(1) * thin;
        for at in (0..head)
            .step_by(thin)
            .chain((head..len).step_by(stride))
            .chain([len - 1])
        {
            visit(Edit::Cut { at }, &original[..at]);
        }
        // 文件头：每个字节分别翻几种位
        let mut n = 0;
        for at in 0..len.min(HEADER) {
            for mask in [0x01, 0x80, 0xFF] {
                n += 1;
                if (n - 1) % thin != 0 {
                    continue;
                }
                buf[at] ^= mask;
                visit(Edit::Flip { at, mask }, &buf);
                buf[at] ^= mask;
            }
        }
    }
    // 全文件随机改一个字节
    for _ in 0..share(RANDOM_BYTES) {
        let at = rng.below(len);
        let value = rng.next() as u8;
        let old = std::mem::replace(&mut buf[at], value);
        visit(Edit::Set { at, value }, &buf);
        buf[at] = old;
    }
    // 在随机位置盖上边界整数
    for _ in 0..share(STOMPS) {
        let width = if rng.next() & 1 == 0 { 2 } else { 4 };
        if len < width {
            continue;
        }
        let at = rng.below(len - width + 1);
        let value = EDGE_VALUES[rng.below(EDGE_VALUES.len())];
        let big_endian = rng.next() & 1 == 0;
        let saved = buf[at..at + width].to_vec();
        buf[at..at + width].copy_from_slice(&int_bytes(value, width, big_endian));
        let value = if width == 2 { value & 0xFFFF } else { value };
        visit(
            Edit::Stomp {
                at,
                width,
                value,
                big_endian,
            },
            &buf,
        );
        buf[at..at + width].copy_from_slice(&saved);
    }
    // 连着几个字节全换成随机的
    for _ in 0..share(BURSTS) {
        let count = 2 + rng.below(7);
        if len < count {
            continue;
        }
        let at = rng.below(len - count + 1);
        let saved = buf[at..at + count].to_vec();
        for byte in &mut buf[at..at + count] {
            *byte = rng.next() as u8;
        }
        visit(Edit::Burst { at, count }, &buf);
        buf[at..at + count].copy_from_slice(&saved);
    }
    // 一段全 0 或全 0xFF
    for _ in 0..share(FILLS) {
        let count = 1 + rng.below(len.min(16));
        let at = rng.below(len - count + 1);
        let value = if rng.next() & 1 == 0 { 0x00 } else { 0xFF };
        let saved = buf[at..at + count].to_vec();
        buf[at..at + count].fill(value);
        visit(Edit::Fill { at, count, value }, &buf);
        buf[at..at + count].copy_from_slice(&saved);
    }
    // 结构错位：把一段复制到别处，或者整段删掉
    for _ in 0..share(SPLICES) {
        let count = 1 + rng.below(len.min(64));
        let from = rng.below(len - count + 1);
        let to = rng.below(len + 1);
        let mut spliced = original.to_vec();
        spliced.splice(to..to, original[from..from + count].iter().copied());
        visit(Edit::Insert { from, count, to }, &spliced);
        let at = rng.below(len - count + 1);
        let mut removed = original.to_vec();
        removed.drain(at..at + count);
        visit(Edit::Remove { at, count }, &removed);
    }
    // 末尾多出一些垃圾
    for _ in 0..share(APPENDS) {
        let count = 1 + rng.below(64);
        let mut longer = original.to_vec();
        longer.extend((0..count).map(|_| rng.next() as u8));
        visit(Edit::Append { count }, &longer);
    }
    // 词典里的片段：随便找个位置插进去，再换个说法盖上去
    if !words.is_empty() {
        for _ in 0..share(WORDS) {
            let word = rng.below(words.len());
            let at = rng.below(len + 1);
            let mut inserted = original.to_vec();
            inserted.splice(at..at, words[word].iter().copied());
            visit(
                Edit::Word {
                    at,
                    word,
                    over: false,
                },
                &inserted,
            );
            let mut covered = original.to_vec();
            covered.splice(
                at..(at + words[word].len()).min(len),
                words[word].iter().copied(),
            );
            visit(
                Edit::Word {
                    at,
                    word,
                    over: true,
                },
                &covered,
            );
        }
    }
}
