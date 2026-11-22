//! “详细信息”面板的内容：文件、相机与拍摄参数（EXIF）、GPS 位置，以及文件里夹带的文字。
//!
//! 这里把元数据整理成一份给人看的清单（分组的“名称：内容”）；怎么排版、滚动与绘制是
//! [`crate::ui::sheet`] 的事。

mod exif;
#[cfg(test)]
mod tests;

use crate::codec::icc;
use crate::meta::Metadata;
use crate::source::human_size;

/// 一行：名称与内容。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    pub value: String,
}

/// 一组，带标题。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub title: &'static str,
    pub rows: Vec<Row>,
}

impl Group {
    fn new(title: &'static str) -> Self {
        Self {
            title,
            rows: Vec::new(),
        }
    }

    /// 有内容才加一行。
    fn add(&mut self, label: &str, value: Option<String>) {
        if let Some(value) = value.filter(|v| !v.is_empty()) {
            self.rows.push(Row {
                label: label.into(),
                value,
            });
        }
    }
}

/// 整份清单。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sheet {
    pub groups: Vec<Group>,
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
        (Some(name), _) if name.is_empty() => Some("已转换为 sRGB".into()),
        (Some(name), _) => Some(format!("{name}（已转换为 sRGB）")),
        (None, Some(icc)) => Some(icc::description(icc).unwrap_or_else(|| "有（没有名称）".into())),
        (None, None) => None,
    }
}

/// 整理出一张图的清单。没有 EXIF 也没有夹带的文字时，明说没有，免得人以为是程序读不出来。
pub fn build(file: &File, meta: &Metadata) -> Sheet {
    let mut about = Group::new("文件");
    about.add("名称", Some(file.name.into()));
    about.add("格式", Some(file.summary.into()));
    about.add("大小", file.bytes.map(human_size));
    about.add("色彩配置", profile_line(meta));
    let mut groups = vec![about];
    groups.extend(meta.exif.as_deref().map(exif::groups).unwrap_or_default());
    let mut text = Group::new("文字");
    for (name, value) in &meta.notes {
        text.add(name, Some(value.clone()));
    }
    if !text.rows.is_empty() {
        groups.push(text);
    }
    if groups.len() == 1 {
        let mut none = Group::new("拍摄信息");
        none.add("EXIF", Some("没有".into()));
        groups.push(none);
    }
    Sheet { groups }
}
