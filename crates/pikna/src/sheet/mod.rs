//! “详细信息”面板的内容：文件、相机与拍摄参数（EXIF）、GPS 位置、XMP 与 IPTC 写的说明，
//! 以及文件里夹带的文字。
//!
//! 这里把元数据整理成一份给人看的清单（分组的“名称：内容”）；怎么排版、滚动与绘制是
//! [`crate::ui::sheet`] 的事。

mod exif;
#[cfg(test)]
pub(crate) mod fuzz_tests;
#[cfg(test)]
mod tests;

use pikna_raster::Stats;

use crate::codec::icc;
use crate::i18n::{tr, tr_fmt};
use crate::meta::{iptc, xmp, Metadata};
use crate::source::human_size;

/// 一行：名称与内容。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    pub value: String,
}

/// 直方图的内容。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plot {
    /// 还在数：先把位置留出来，数完了画面不用跟着挪。
    Waiting,
    /// 红、绿、蓝各 256 档的像素个数。
    Bins(Box<[[u64; 256]; 3]>),
}

/// 一组，带标题；可以带一幅直方图（画在标题下面、各行上面）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub title: &'static str,
    pub plot: Option<Plot>,
    pub rows: Vec<Row>,
}

impl Group {
    fn new(title: &'static str) -> Self {
        Self {
            title,
            plot: None,
            rows: Vec::new(),
        }
    }

    /// 有内容才加一行。文字先过 [`plain`]：各处解析出来的字符串，到这里一律规规矩矩。
    fn add(&mut self, label: &str, value: Option<String>) {
        let label = plain(label).replace('\n', " ");
        let Some(value) = value.map(|v| plain(&v)) else {
            return;
        };
        if !label.is_empty() && !value.is_empty() {
            self.rows.push(Row { label, value });
        }
    }
}

/// 给人看的文字：文件里取出的字符串常带着填充的 NUL、乱码里的控制字符，对人没有意义，去掉；
/// 制表符当空格；换行留着（说明与提示词常常有好几行），回车随之去掉；首尾的空白不要。
fn plain(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .filter_map(|c| match c {
            '\n' => Some('\n'),
            '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect();
    cleaned.trim().to_owned()
}

/// 整份清单。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sheet {
    pub groups: Vec<Group>,
}

/// 颜色统计的进展：统计在后台数，面板先摆出来，数完了再填。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tally {
    Pending,
    Ready(Box<Stats>),
    /// 没数成（线程起不来，或者数到一半被放弃了）。
    Failed,
}

/// 整数按三位一组加逗号：`1234567` → `1,234,567`。
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl Sheet {
    /// 动画的写法：[`Sheet::with_colors_per`] 按“帧”。测试里图省事用。
    #[cfg(test)]
    pub fn with_colors(self, tally: &Tally) -> Self {
        self.with_colors_per(tally, false)
    }

    /// 在“文件”一组后面加上“颜色”一组（直方图与颜色数）；没数成就什么也不加。
    /// 多张合起来数时，括号里把每一张叫作“页”（`paged`，多页文档）或“帧”（动画）。
    /// 两种叫法各是一整句，不拼零件：别的语言里数量与名词的搭配不一样。
    pub fn with_colors_per(mut self, tally: &Tally, paged: bool) -> Self {
        let mut group = Group::new(tr("颜色"));
        match tally {
            Tally::Pending => {
                group.plot = Some(Plot::Waiting);
                group.add(tr("颜色数"), Some(tr("正在数…").into()));
            }
            Tally::Ready(stats) => {
                group.plot = Some(Plot::Bins(Box::new(stats.bins)));
                let count = match (stats.pixels, stats.frames) {
                    (0, _) => tr("没有（全透明）").into(),
                    (_, 0 | 1) => thousands(u64::from(stats.colors)),
                    // 动画是全部帧合起来数的，写明，免得人以为只是眼前这一帧
                    (_, frames) => {
                        let colors = thousands(u64::from(stats.colors));
                        if paged {
                            tr_fmt!(
                                "{colors}（{frames} 页合计）",
                                colors = colors,
                                frames = frames
                            )
                        } else {
                            tr_fmt!(
                                "{colors}（{frames} 帧合计）",
                                colors = colors,
                                frames = frames
                            )
                        }
                    }
                };
                group.add(tr("颜色数"), Some(count));
            }
            Tally::Failed => return self,
        }
        let at = self.groups.len().min(1);
        self.groups.insert(at, group);
        self
    }
}

/// 面板里“文件”一组的内容。
pub struct File<'a> {
    pub name: &'a str,
    /// 格式与尺寸的说明，例如“JPEG 6000×4000”。
    pub summary: &'a str,
    pub bytes: Option<u64>,
}

/// 色彩配置一栏写什么：载入时换算过的写原来的名字，没换算的写文件里带的那份。
fn profile_line(meta: &Metadata) -> Option<String> {
    match (&meta.converted_from, &meta.icc) {
        (Some(name), _) if name.is_empty() => Some(tr("已转换为 sRGB").into()),
        (Some(name), _) => Some(tr_fmt!("{name}（已转换为 sRGB）", name = name)),
        (None, Some(icc)) => {
            Some(icc::description(icc).unwrap_or_else(|| tr("有（没有名称）").into()))
        }
        (None, None) => None,
    }
}

/// 整理出一张图的清单。没有 EXIF 也没有夹带的文字时，明说没有，免得人以为是程序读不出来。
pub fn build(file: &File, meta: &Metadata) -> Sheet {
    let mut about = Group::new(tr("文件"));
    about.add(tr("名称"), Some(file.name.into()));
    about.add(tr("格式"), Some(file.summary.into()));
    about.add(tr("大小"), file.bytes.map(human_size));
    about.add(tr("色彩配置"), profile_line(meta));
    let mut groups = vec![about];
    let xmp = meta.xmp.as_deref().map(xmp::parse).unwrap_or_default();
    let iptc = meta.iptc.as_deref().map(iptc::parse).unwrap_or_default();
    groups.extend(exif::groups(
        meta.exif.as_deref().unwrap_or_default(),
        &xmp,
        &iptc,
    ));
    let mut text = Group::new(tr("文字"));
    for (name, value) in &meta.notes {
        text.add(name, Some(value.clone()));
    }
    if !text.rows.is_empty() {
        groups.push(text);
    }
    if groups.len() == 1 {
        let mut none = Group::new(tr("拍摄信息"));
        none.add("EXIF", Some(tr("没有").into()));
        groups.push(none);
    }
    Sheet { groups }
}
