//! 另存为与批量转换两个面板共用的一行：WebP 用无损还是有损。
//! 同 [`super::jpeg_rows`] 一样收在一处，两个面板才不会各写各的。

use super::explain::Topic;
use crate::encode::Options;
use crate::i18n::tr;
use crate::ui::form::{Field, Form};

/// 这组选项占的行数。
pub(super) const ROWS: usize = 1;

/// 这一行说的是哪一项（说明区讲它，见 [`super::explain`]）。
pub(super) fn topic() -> Option<Topic> {
    Some(Topic::WebpLossless)
}

/// 字段，起点是上次用的选择。
pub(super) fn field(lossless: bool) -> Field {
    Field::check(tr("无损 WebP（逐像素不变）"), lossless)
}

/// 表单里第 `row` 行现在的选择。
pub(super) fn read(form: &Form, row: usize) -> bool {
    form.checked(row)
}

/// 这一行显示或隐藏：输出不是 WebP 时同选的格式无关，不占地方。
pub(super) fn show(form: &mut Form, row: usize, shown: bool) {
    form.set_field_hidden(row, !shown);
}

/// 这组选项是不是还保持默认（藏起来的算没动）。
pub(super) fn untouched(form: &Form, row: usize) -> bool {
    form.is_hidden(row) || read(form, row) == Options::default().webp_lossless
}
