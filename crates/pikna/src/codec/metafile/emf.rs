//! EMF（增强型图元文件）的结构：认文件头，把记录过一遍筛，补好头里缺的尺寸。
//!
//! 图元文件记的是一串 GDI 调用，系统重放时照单执行。绝大多数记录只是画图与改状态，但有几类会去碰
//! 画布之外的东西：设色彩配置文件的（`SETICMPROFILE`、`CREATECOLORSPACE`，记录里带着文件名，
//! 路径可以指向网络共享，一打开系统就向远程主机出示本机的登录凭据）、打印机转义（`EXTESCAPE`、
//! `DRAWESCAPE`、`NAMEDESCAPE`、`STARTDOC`）、OpenGL 与像素格式。这些都不是显示一张图要的，
//! 所以交给系统之前先把记录一条条过一遍，只放行画图与改状态的，其余的当场丢掉。
//!
//! 色彩管理一概关着：位图头里可以“链接”一份色彩配置文件（也是文件名），只有色彩管理开着时系统才会去读，
//! 所以 `SETICMMODE` 放行，但开的一律改成关的。
//!
//! EMF+ 装在注释记录里，里面的图像对象还可以嵌一整个图元文件（WMF 或 EMF）：嵌着的那份系统会原样重放，
//! 不经过这里的筛。认出这样的对象，就把那条 EMF+ 记录原地改成无害的注释（长度不变）。
//!
//! 顺带把文件的框架理顺：每条记录的长度要对得上，文件缺了结尾记录或在记录中间断了（下载到一半的文件）
//! 就留下读得到的部分、补上结尾，头里的字节数与记录数照实改；头里没填或填错的尺寸，用另一处的信息补上。
//! 这样交给系统的东西，框架一定是完整的。

use crate::i18n::tr;
use std::collections::HashMap;

/// 头记录的类型。
const EMR_HEADER: u32 = 1;
/// 结尾记录的类型。
const EMR_EOF: u32 = 14;
/// 设色彩管理开关的记录；参数是 1（关）、2（开）、3（查询）。
const EMR_SET_ICM_MODE: u32 = 98;
const ICM_OFF: u32 = 1;
/// 注释记录的类型：EMF+ 就装在里面。
const EMR_COMMENT: u32 = 70;
/// 注释记录里 EMF+ 的标识：8 字节记录头、4 字节数据长度之后的 4 个字节。
const EMF_PLUS: &[u8; 4] = b"EMF+";
/// EMF+ 的记录：长度 12 的记录头（类型、标志、记录长度、数据长度）。
const PLUS_HEAD: usize = 12;
/// EMF+ 的对象记录与无害的注释记录。
const PLUS_OBJECT: u16 = 0x4008;
const PLUS_COMMENT: u16 = 0x4003;
/// EMF+ 图像对象里嵌着图元文件的样子：版本号（两种）之后，类型是 2（图元文件）。
const NESTED: [[u8; 8]; 2] = [
    [0x01, 0x10, 0xC0, 0xDB, 2, 0, 0, 0],
    [0x02, 0x10, 0xC0, 0xDB, 2, 0, 0, 0],
];
/// 头记录里的签名，“ EMF”。
const SIGNATURE: u32 = 0x464D_4520;
/// 头记录最短的长度：Windows 95 时代的 EMF 头是 88 字节，后来加了像素格式与 OpenGL 标志（100），
/// 再加上以微米计的尺寸（108）。
const MIN_HEADER: usize = 88;
/// 结尾记录：类型、长度、调色板项数（0）、调色板偏移（16）、再一次的长度。
const EOF_RECORD: [u8; 20] = [
    14, 0, 0, 0, 20, 0, 0, 0, 0, 0, 0, 0, 16, 0, 0, 0, 20, 0, 0, 0,
];
/// 头里没有设备尺寸时拿来补的：一块 1920×1080 的屏幕，508×286 毫米。
const DEVICE: (i32, i32) = (1920, 1080);
const MILLIMETERS: (i32, i32) = (508, 286);

/// 头记录里各字段的位置。
mod at {
    /// `rclBounds`：画出来的内容占的矩形，设备像素，含右下边。
    pub(super) const BOUNDS: usize = 8;
    /// `rclFrame`：图的画面，0.01 毫米，含左上、不含右下。
    pub(super) const FRAME: usize = 24;
    pub(super) const SIGNATURE: usize = 40;
    pub(super) const BYTES: usize = 48;
    pub(super) const RECORDS: usize = 52;
    /// `nDescription` 与 `offDescription`。
    pub(super) const DESCRIPTION: usize = 60;
    pub(super) const PALETTE: usize = 68;
    /// `szlDevice`：参考设备的像素数。
    pub(super) const DEVICE: usize = 72;
    /// `szlMillimeters`：参考设备的毫米数。
    pub(super) const MILLIMETERS: usize = 80;
    /// `cbPixelFormat` 与 `offPixelFormat`（100 字节以上的头才有）。
    pub(super) const PIXEL_FORMAT: usize = 88;
    pub(super) const OPENGL: usize = 96;
    /// 有 `OPENGL` 这一项的头至少多长。
    pub(super) const WITH_OPENGL: usize = 100;
}

/// 筛过的 EMF。
pub(super) struct Clean {
    pub bytes: Vec<u8>,
    /// 图的画面大小（0.01 毫米）：只有宽高的比例有用。
    pub frame: (i64, i64),
    /// 因为会碰外部世界、或者与画面无关而丢掉的记录条数（含嵌着图元文件、被改成注释的 EMF+ 记录）。
    pub refused: usize,
    /// 文件在记录中间断了，或者没有结尾记录：只留下了读得到的部分。
    pub cut_short: bool,
}

/// 头里的一个小端 u32。
fn word(data: &[u8], at: usize) -> Option<u32> {
    let bytes: [u8; 4] = data.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn int(data: &[u8], at: usize) -> Option<i32> {
    word(data, at).map(|n| n as i32)
}

/// 改头里的一个 u32。只用在头记录之内的位置（调用前核对过头的长度）。
fn put(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

/// 数据像不像 EMF：第一条记录是头记录，签名在位。
pub(super) fn is_emf(data: &[u8]) -> bool {
    word(data, 0) == Some(EMR_HEADER)
        && word(data, at::SIGNATURE) == Some(SIGNATURE)
        && word(data, 4).is_some_and(|size| size as usize >= MIN_HEADER)
}

/// 重放起来只是画图、改画图状态的记录：除了头记录（只认第一条）与结尾记录（自己补），
/// 就是 1 到 97 号（含注释，EMF+ 就装在注释里），加上后来补的几条画图的（半透明、透明色、渐变）与
/// 文字对齐、文字排版方向、小字符串输出。色彩配置文件、打印机转义、OpenGL、字体映射一类的都不在其中。
pub(super) fn allowed(kind: u32) -> bool {
    matches!(kind, 2..=13 | 15..=97 | 108 | 114..=116 | 118 | 120)
}

/// 把 EMF 筛一遍。文件头不对，或者连尺寸都没有（图是空的）就是错误。
pub(super) fn clean(data: &[u8]) -> Result<Clean, String> {
    if !is_emf(data) {
        return Err(tr("文件头不是 EMF 的").into());
    }
    let head = word(data, 4).unwrap_or_default() as usize;
    if !head.is_multiple_of(4) || head > data.len() {
        return Err(tr("头记录不完整").into());
    }
    let mut bytes = Vec::with_capacity(data.len() + EOF_RECORD.len());
    bytes.extend_from_slice(&data[..head]);
    let (mut records, mut refused, mut cut_short) = (1u32, 0usize, true);
    // EMF+ 对象被切成几块时，每个对象上一块的末尾
    let mut tails = HashMap::new();
    let mut at = head;
    while let (Some(kind), Some(size)) = (word(data, at), word(data, at + 4)) {
        let size = size as usize;
        // 长度要放得下记录头、按 4 字节对齐、不超出文件：不对就是文件在这里坏了或断了，后面的不要
        if size < 8 || !size.is_multiple_of(4) || size > data.len() - at {
            break;
        }
        if kind == EMR_EOF {
            cut_short = false;
            break;
        }
        if kind == EMR_SET_ICM_MODE && size >= 12 {
            // 放行，但一律改成关
            bytes.extend_from_slice(&data[at..at + 8]);
            bytes.extend_from_slice(&ICM_OFF.to_le_bytes());
            bytes.extend_from_slice(&data[at + 12..at + size]);
            records += 1;
        } else if allowed(kind) {
            let start = bytes.len();
            bytes.extend_from_slice(&data[at..at + size]);
            if kind == EMR_COMMENT {
                refused += defuse_nested(&mut bytes[start..], &mut tails);
            }
            records += 1;
        } else {
            refused += 1;
        }
        at += size;
    }
    bytes.extend_from_slice(&EOF_RECORD);
    records += 1;
    let frame = fix_header(&mut bytes, head, records)?;
    Ok(Clean {
        bytes,
        frame,
        refused,
        cut_short,
    })
}

/// 把 EMF+ 注释里嵌着图元文件的对象记录改成无害的注释（原地改，长度不变），返回改了几条。
///
/// 对象太大时 EMF+ 把它切成几块连着放（标志里有“续”的那一位），认的样子可能正好被切在两块之间：
/// 所以每个对象记着上一块的最后几个字节，和这一块接起来再找。被改掉的是认的样子的末尾所在的那一块，
/// 对象缺了一块，系统拼不出来，也就不会当图元文件去放。
fn defuse_nested(comment: &mut [u8], tails: &mut HashMap<u8, Vec<u8>>) -> usize {
    if comment.get(12..16) != Some(&EMF_PLUS[..]) {
        return 0;
    }
    let mut defused = 0;
    let mut at = 16;
    while let Some(head) = comment.get(at..at + PLUS_HEAD) {
        let kind = u16::from_le_bytes([head[0], head[1]]);
        let flags = u16::from_le_bytes([head[2], head[3]]);
        let size = word(head, 4).unwrap_or_default() as usize;
        let data_size = word(head, 8).unwrap_or_default() as usize;
        // 长度要放得下记录头、按 4 字节对齐、不超出注释：不对就是坏了，后面的不看
        if size < PLUS_HEAD || !size.is_multiple_of(4) || size > comment.len() - at {
            break;
        }
        if kind == PLUS_OBJECT {
            let id = (flags & 0xFF) as u8;
            let start = at + PLUS_HEAD;
            let end = start + data_size.min(size - PLUS_HEAD);
            let mut window = tails.remove(&id).unwrap_or_default();
            window.extend_from_slice(&comment[start..end]);
            let nested = NESTED
                .iter()
                .any(|shape| window.windows(shape.len()).any(|part| part == shape));
            if nested {
                comment[at..at + 2].copy_from_slice(&PLUS_COMMENT.to_le_bytes());
                comment[at + 2..at + 4].fill(0);
                defused += 1;
            } else if flags & 0x8000 != 0 {
                tails.insert(id, window[window.len().saturating_sub(7)..].to_vec());
            }
        }
        at += size;
    }
    defused
}

/// 头里的矩形（左、上、右、下）。
fn rect(bytes: &[u8], at: usize) -> [i32; 4] {
    [0, 4, 8, 12].map(|n| int(bytes, at + n).unwrap_or_default())
}

/// 改头记录：字节数与记录数照实写；画图用不着、却可能引着系统去读头记录之外的字段（说明文字、
/// 调色板、像素格式、OpenGL 标志）归零；参考设备的尺寸与图的画面缺了就补。返回画面大小。
fn fix_header(bytes: &mut [u8], head: usize, records: u32) -> Result<(i64, i64), String> {
    let total = u32::try_from(bytes.len()).map_err(|_| tr("文件太大").to_string())?;
    put(bytes, at::BYTES, total);
    put(bytes, at::RECORDS, records);
    for field in [at::DESCRIPTION, at::DESCRIPTION + 4, at::PALETTE] {
        put(bytes, field, 0);
    }
    if head >= at::WITH_OPENGL {
        for field in [at::PIXEL_FORMAT, at::PIXEL_FORMAT + 4, at::OPENGL] {
            put(bytes, field, 0);
        }
    }

    let pair = |bytes: &[u8], at: usize| {
        (
            int(bytes, at).unwrap_or_default(),
            int(bytes, at + 4).unwrap_or_default(),
        )
    };
    let mut device = pair(bytes, at::DEVICE);
    let mut millimeters = pair(bytes, at::MILLIMETERS);
    if [device.0, device.1, millimeters.0, millimeters.1]
        .iter()
        .any(|&n| n <= 0)
    {
        device = DEVICE;
        millimeters = MILLIMETERS;
        for (field, (x, y)) in [(at::DEVICE, device), (at::MILLIMETERS, millimeters)] {
            put(bytes, field, x as u32);
            put(bytes, field + 4, y as u32);
        }
    }

    let [left, top, right, bottom] = rect(bytes, at::FRAME);
    let (width, height) = (
        i64::from(right) - i64::from(left),
        i64::from(bottom) - i64::from(top),
    );
    if width > 0 && height > 0 {
        return Ok((width, height));
    }
    // 没填画面：按画出来的内容占多大算（设备像素换成 0.01 毫米）
    let [left, top, right, bottom] = rect(bytes, at::BOUNDS);
    let (pixels_w, pixels_h) = (
        i64::from(right) - i64::from(left) + 1,
        i64::from(bottom) - i64::from(top) + 1,
    );
    let width = pixels_w * i64::from(millimeters.0) * 100 / i64::from(device.0);
    let height = pixels_h * i64::from(millimeters.1) * 100 / i64::from(device.1);
    if pixels_w <= 0 || pixels_h <= 0 || width <= 0 || height <= 0 {
        return Err(tr("图元文件没有尺寸（画面与内容的范围都是空的）").into());
    }
    let (right, bottom) = (
        i32::try_from(width).map_err(|_| tr("图元文件的尺寸大得不对").to_string())?,
        i32::try_from(height).map_err(|_| tr("图元文件的尺寸大得不对").to_string())?,
    );
    for (field, value) in [(0, 0), (4, 0), (8, right), (12, bottom)] {
        put(bytes, at::FRAME + field, value as u32);
    }
    Ok((width, height))
}
