//! 数连着按了几下：文字框里双击选词、三击选整行要用。

use std::time::{Duration, Instant};

/// 两次按下相差不超过这么多像素才算在同一个地方。
const SLOP: f64 = 4.0;

/// 连着按了几下。两次按下的间隔不超过 `interval`、位置相差不超过 [`SLOP`] 就算连着；
/// 数到第三下之后，第四下重新从一算起，和常见的文字框一样：连点四下，第四下又只是放光标。
#[derive(Default)]
pub(super) struct Clicks {
    last: Option<(Instant, (f64, f64), u8)>,
}

impl Clicks {
    /// 在 `at` 处、`now` 时刻按下了一次：这是连着的第几下（从 1 起）。
    pub(super) fn press(&mut self, now: Instant, at: (f64, f64), interval: Duration) -> u8 {
        let n = match self.last {
            Some((t, p, n))
                if n < 3
                    && now.saturating_duration_since(t) <= interval
                    && super::dist(p, at) <= SLOP =>
            {
                n + 1
            }
            _ => 1,
        };
        self.last = Some((now, at, n));
        n
    }
}

#[cfg(test)]
mod tests;
