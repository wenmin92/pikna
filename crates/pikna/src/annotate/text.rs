//! 一次文字录入的编辑态:写在哪(图像坐标)、写了什么、光标在哪、输入法没定稿的那一段。
//! 纯逻辑,不碰窗口与字体。多行:回车换行,点击别处或 Esc 收尾。
//!
//! 从贴图 POC 的单行版扩展而来:光标移动有左右与上下(按 `\n` 分行,没有自动换行——
//! 框多宽字就多宽,与 Snipaste 的文字标注一致),Home/End 到行首行尾。

/// 一次文字录入。
#[derive(Clone, Debug, PartialEq)]
pub struct TextSession {
    /// 落点(图像坐标):行框的左上角。
    pub anchor: (f64, f64),
    /// 已定稿的文字(按字符,不是字节——中文一格一个;`\n` 换行)。
    text: Vec<char>,
    /// 光标在第几个字符前面。
    caret: usize,
    /// 输入法正在编辑、还没定稿的一段:显示在光标处,不属正文。
    preedit: String,
}

impl TextSession {
    pub fn new(anchor: (f64, f64)) -> Self {
        Self {
            anchor,
            text: Vec::new(),
            caret: 0,
            preedit: String::new(),
        }
    }

    /// 定稿的正文。
    pub fn text(&self) -> String {
        self.text.iter().collect()
    }

    /// 光标所在的 `(行, 列)`(从 0 起,按 `\n` 分行)。画光标线与上下移动用。
    pub fn caret_line_col(&self) -> (usize, usize) {
        let mut line = 0;
        let mut col = 0;
        for &c in &self.text[..self.caret.min(self.text.len())] {
            if c == '\n' {
                line += 1;
                col = 0;
            } else {
                col += 1;
            }
        }
        (line, col)
    }

    /// 塞进定稿的文字(输入法 commit,或直接打出来的字符)。
    pub fn insert(&mut self, s: &str) {
        let add: Vec<char> = s.chars().collect();
        let n = add.len();
        self.text.splice(self.caret..self.caret, add);
        self.caret += n;
    }

    /// 换行(回车)。
    pub fn newline(&mut self) {
        self.insert("\n");
    }

    /// 退格:光标前有字就删一个;输入法拿着键盘时这个键根本到不了这里。
    pub fn backspace(&mut self) {
        if self.caret > 0 {
            self.caret -= 1;
            self.text.remove(self.caret);
        }
    }

    /// 前向删除:光标后有字就删一个,光标不动。
    pub fn delete(&mut self) {
        if self.caret < self.text.len() {
            self.text.remove(self.caret);
        }
    }

    /// 光标左右走一格(跨行:左过行首到上一行尾,右过行尾到下一行首,天然如此)。
    pub fn move_caret(&mut self, step: i32) {
        self.caret = (self.caret as i32 + step).clamp(0, self.text.len() as i32) as usize;
    }

    /// 光标上下移一行,列尽量保持(目标行短就落在行尾)。
    pub fn move_line(&mut self, step: i32) {
        let breaks = line_breaks(&self.text);
        let (line, col) = self.caret_line_col();
        let target = (line as i32 + step).clamp(0, breaks.len() as i32 - 1) as usize;
        let (start, end) = breaks[target];
        self.caret = (start + col).min(end);
    }

    /// 光标到行首/行尾(`end` 为 true 是行尾)。
    pub fn caret_to_end(&mut self, end: bool) {
        let breaks = line_breaks(&self.text);
        let (line, _) = self.caret_line_col();
        let (start, stop) = breaks[line];
        self.caret = if end { stop } else { start };
    }

    /// 输入法的未定稿变了(空串是组合取消/结束)。
    pub fn set_preedit(&mut self, s: &str) {
        self.preedit = s.to_string();
    }

    /// 显示出来的未定稿(宿主画在光标处)。
    pub fn preedit(&self) -> &str {
        &self.preedit
    }

    /// 光标前定稿的文字(画光标线量位置用,按行切是宿主的事)。
    pub fn before_caret(&self) -> String {
        self.text[..self.caret].iter().collect()
    }

    /// 显示出来的全部:光标前正文 + 输入法的未定稿 + 光标后正文。
    /// 预览蒙版按它栅格化,未定稿显示在正确的位置而不是串尾。
    pub fn shown(&self) -> String {
        let before: String = self.text[..self.caret].iter().collect();
        let after: String = self.text[self.caret..].iter().collect();
        format!("{before}{}{after}", self.preedit)
    }

    /// 是不是一个字也没写(空串落成什么也不是)。
    pub fn empty(&self) -> bool {
        self.text.iter().all(|c| c.is_whitespace()) && self.preedit.is_empty()
    }
}

/// 每行的 `[起, 止)` 字符下标(不含 `\n` 本身)。空文本也有一行 `[0, 0)`。
fn line_breaks(text: &[char]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, &c) in text.iter().enumerate() {
        if c == '\n' {
            out.push((start, i));
            start = i + 1;
        }
    }
    out.push((start, text.len()));
    out
}
