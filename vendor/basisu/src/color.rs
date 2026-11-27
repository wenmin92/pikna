//! `Color32`: a 32-bit RGBA color stored as the four bytes `c` in r, g, b, a
//! order. The setters use C-style truncating casts, so assigning a value wider
//! than a byte wraps mod 256.

/// 32-bit RGBA color; `c` holds the bytes in r, g, b, a order.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Color32 {
    pub c: [u8; 4],
}

impl Color32 {
    /// Truncating set: each argument is cast to `u8`, so a value wider than a
    /// byte wraps mod 256.
    #[inline]
    pub fn new(vr: u32, vg: u32, vb: u32, va: u32) -> Self {
        Self {
            c: [vr as u8, vg as u8, vb as u8, va as u8],
        }
    }

    /// Red channel (`c[0]`).
    #[inline]
    pub fn r(&self) -> u8 {
        self.c[0]
    }
    /// Green channel (`c[1]`).
    #[inline]
    pub fn g(&self) -> u8 {
        self.c[1]
    }
    /// Blue channel (`c[2]`).
    #[inline]
    pub fn b(&self) -> u8 {
        self.c[2]
    }
    /// Alpha channel (`c[3]`).
    #[inline]
    pub fn a(&self) -> u8 {
        self.c[3]
    }

    /// Truncating assignment: each argument is cast to `u8`, wrapping mod 256.
    #[inline]
    pub fn set(&mut self, vr: u32, vg: u32, vb: u32, va: u32) {
        self.c = [vr as u8, vg as u8, vb as u8, va as u8];
    }
}

impl core::ops::Index<usize> for Color32 {
    type Output = u8;
    /// Byte access by channel index: 0 = r, 1 = g, 2 = b, 3 = a.
    #[inline]
    fn index(&self, i: usize) -> &u8 {
        &self.c[i]
    }
}

impl core::ops::IndexMut<usize> for Color32 {
    /// Mutable byte access by channel index: 0 = r, 1 = g, 2 = b, 3 = a.
    #[inline]
    fn index_mut(&mut self, i: usize) -> &mut u8 {
        &mut self.c[i]
    }
}
