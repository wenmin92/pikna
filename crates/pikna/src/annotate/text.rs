//! Text annotation editing state: anchor in image coordinates, characters, caret,
//! selection anchor, and active IME preedit segment. Pure logic with no window/font deps.

/// Active inline text annotation editor.
#[derive(Clone, Debug, PartialEq)]
pub struct TextSession {
    /// Top-left anchor in image coordinates.
    pub anchor: (f64, f64),
    /// Committed characters (`\n` separates lines; no soft wrap).
    text: Vec<char>,
    /// Caret position as a character index (`0..=text.len()`).
    caret: usize,
    /// Selection anchor when a range is highlighted (`None` = bare caret).
    sel: Option<usize>,
    /// Active IME preedit text shown at the caret (not part of committed text).
    preedit: String,
}

impl TextSession {
    pub fn new(anchor: (f64, f64)) -> Self {
        Self {
            anchor,
            text: Vec::new(),
            caret: 0,
            sel: None,
            preedit: String::new(),
        }
    }

    /// Re-open an existing finalized text annotation for live editing.
    pub fn from_existing(anchor: (f64, f64), existing: &str) -> Self {
        let chars: Vec<char> = existing.chars().collect();
        let len = chars.len();
        Self {
            anchor,
            text: chars,
            caret: len,
            sel: None,
            preedit: String::new(),
        }
    }

    /// Current `(line, col)` of the caret (0-based, split on `\n`).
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

    /// Ordered selected character range `(start, end)` if a non-empty selection exists.
    pub fn selected_range(&self) -> Option<(usize, usize)> {
        let anchor = self.sel?;
        if anchor == self.caret {
            None
        } else {
            Some((anchor.min(self.caret), anchor.max(self.caret)))
        }
    }

    /// Copy of currently selected text, or `None` when there is no selection.
    pub fn selected_text(&self) -> Option<String> {
        let (a, b) = self.selected_range()?;
        Some(self.text[a..b].iter().collect())
    }

    /// Select all characters in the text box (`Ctrl+A`).
    pub fn select_all(&mut self) {
        if self.text.is_empty() {
            self.sel = None;
            self.caret = 0;
        } else {
            self.sel = Some(0);
            self.caret = self.text.len();
        }
    }

    /// Committed text as a String.
    #[cfg(test)]
    pub fn text(&self) -> String {
        self.text.iter().collect()
    }

    #[cfg(test)]
    pub fn preedit(&self) -> &str {
        &self.preedit
    }

    /// Delete the selected range if present, placing the caret at its start.
    pub fn delete_selection(&mut self) -> bool {
        let Some((a, b)) = self.selected_range() else {
            self.sel = None;
            return false;
        };
        self.text.drain(a..b);
        self.caret = a;
        self.sel = None;
        true
    }

    /// Remove and return the selected text (`Ctrl+X`).
    pub fn cut(&mut self) -> Option<String> {
        let s = self.selected_text()?;
        self.delete_selection();
        Some(s)
    }

    /// Insert committed text (replacing any active selection).
    pub fn insert(&mut self, s: &str) {
        self.delete_selection();
        let add: Vec<char> = s.chars().collect();
        let n = add.len();
        self.text.splice(self.caret..self.caret, add);
        self.caret += n;
    }

    /// Paste clipboard text (normalizing CRLF to LF and replacing any selection).
    pub fn paste(&mut self, s: &str) {
        let norm = s.replace("\r\n", "\n").replace('\r', "\n");
        if !norm.is_empty() {
            self.insert(&norm);
        }
    }

    pub fn newline(&mut self) {
        self.insert("\n");
    }

    pub fn backspace(&mut self) {
        if self.delete_selection() {
            return;
        }
        if self.caret > 0 {
            self.caret -= 1;
            self.text.remove(self.caret);
        }
    }

    pub fn delete(&mut self) {
        if self.delete_selection() {
            return;
        }
        if self.caret < self.text.len() {
            self.text.remove(self.caret);
        }
    }

    pub fn move_caret_ext(&mut self, step: i32, extend: bool) {
        if !extend {
            if let Some((a, b)) = self.selected_range() {
                self.caret = if step < 0 { a } else { b };
                self.sel = None;
                return;
            }
            self.sel = None;
        } else if self.sel.is_none() {
            self.sel = Some(self.caret);
        }
        self.caret = (self.caret as i32 + step).clamp(0, self.text.len() as i32) as usize;
        if self.sel == Some(self.caret) {
            self.sel = None;
        }
    }

    pub fn move_line_ext(&mut self, step: i32, extend: bool) {
        if extend {
            if self.sel.is_none() {
                self.sel = Some(self.caret);
            }
        } else {
            self.sel = None;
        }
        let breaks = line_breaks(&self.text);
        let (line, col) = self.caret_line_col();
        let target = (line as i32 + step).clamp(0, breaks.len() as i32 - 1) as usize;
        let (start, end) = breaks[target];
        self.caret = (start + col).min(end);
        if self.sel == Some(self.caret) {
            self.sel = None;
        }
    }

    pub fn caret_to_end_ext(&mut self, end: bool, extend: bool) {
        if extend {
            if self.sel.is_none() {
                self.sel = Some(self.caret);
            }
        } else {
            self.sel = None;
        }
        let breaks = line_breaks(&self.text);
        let (line, _) = self.caret_line_col();
        let (start, stop) = breaks[line];
        self.caret = if end { stop } else { start };
        if self.sel == Some(self.caret) {
            self.sel = None;
        }
    }

    /// Position the caret by clicking at offset `(rel_x, rel_y)` relative to `anchor`.
    pub fn set_caret_from_rel(&mut self, rel_x: f64, rel_y: f64, font_size: u32) {
        let breaks = line_breaks(&self.text);
        let line_h = f64::from(font_size.max(10)) * 1.25;
        let line_idx = (rel_y / line_h).floor().max(0.0) as usize;
        let target_line = line_idx.min(breaks.len() - 1);
        let (start, end) = breaks[target_line];
        let mut x = 0.0;
        let mut best = end;
        for (idx, &ch) in self.text.iter().enumerate().take(end).skip(start) {
            let adv = f64::from(font_size.max(10)) * if ch.is_ascii() { 0.56 } else { 1.0 };
            if rel_x < x + adv * 0.5 {
                best = idx;
                break;
            }
            x += adv;
        }
        self.caret = best;
        self.sel = None;
    }

    pub fn set_preedit(&mut self, s: &str) {
        self.preedit = s.to_string();
    }

    pub fn shown(&self) -> String {
        let before: String = self.text[..self.caret].iter().collect();
        let after: String = self.text[self.caret..].iter().collect();
        format!("{before}{}{after}", self.preedit)
    }

    /// Line breaks `(start, end)` for external caret/selection drawing.
    pub fn line_ranges(&self) -> Vec<(usize, usize)> {
        line_breaks(&self.text)
    }

    pub fn empty(&self) -> bool {
        self.text.iter().all(|c| c.is_whitespace()) && self.preedit.is_empty()
    }
}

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
