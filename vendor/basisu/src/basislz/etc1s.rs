//! ETC1S codebook decode and slice transcode. Decompresses the endpoint +
//! selector codebooks and the slice-decode Huffman models using the BasisLZ
//! entropy codec, then decodes slices into per-block indices and emits RGBA32.
//!
//! pikna's copy keeps only the RGBA32 output (and no video frames): the other
//! GPU targets and the cross-frame state of the upstream crate are removed.

use super::amf::ApproxMoveToFront;
use super::decoder::BitwiseDecoder;
use super::huffman::HuffmanDecodingTable;
use crate::color::Color32;
use crate::etc::{get_block_colors5, get_block_colors5_g};

/// Highest previous-component value decoded with endpoint delta model 0.
const COLOR5_PAL0_PREV_HI: i32 = 9;
/// Highest previous-component value decoded with endpoint delta model 1;
/// anything larger uses model 2.
const COLOR5_PAL1_PREV_HI: i32 = 21;

/// Last symbol (256) of the endpoint-prediction alphabet: the four 2-bit
/// predictors of a 2x2 block group fill symbols 0..=255, and this extra symbol
/// signals a repeat run of the previous group's predictors.
const ENDPOINT_PRED_REPEAT_LAST_SYMBOL: u32 = (4 * 4 * 4 * 4 + 1) - 1;
/// Shortest repeat run the encoder emits; decoded run lengths are biased by it.
const ENDPOINT_PRED_MIN_REPEAT_COUNT: u32 = 3;
/// Chunk size of the variable-length repeat count that follows the repeat symbol.
const ENDPOINT_PRED_COUNT_VLC_BITS: u32 = 4;
/// Shortest selector-history RLE run; decoded run lengths are biased by it.
const SELECTOR_HISTORY_BUF_RLE_COUNT_THRESH: u32 = 3;
/// Size (64) of the selector-history RLE run-length alphabet; the last symbol
/// escapes to a VLC-coded count for longer runs.
const SELECTOR_HISTORY_BUF_RLE_COUNT_TOTAL: u32 = 1 << 6;

/// ETC1S endpoint: 5-bit base color + 3-bit intensity.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Endpoint {
    pub color5: Color32,
    pub inten5: u8,
}

/// ETC1S selector block: the 2-bit-per-texel selectors, one byte per row with
/// the four texels packed low-bit-first.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Selector {
    pub selectors: [u8; 4],
}

impl Selector {
    /// Set the 2-bit selector at texel (`x`, `y`).
    pub fn set_selector(&mut self, x: u32, y: u32, val: u32) {
        self.selectors[y as usize] &= !(3 << (x * 2));
        self.selectors[y as usize] |= (val << (x * 2)) as u8;
    }
}

/// The decoded ETC1S codebooks + slice-decode models.
#[derive(Default)]
pub struct Etc1sTranscoder {
    /// Decoded endpoint codebook.
    pub endpoints: Vec<Endpoint>,
    /// Decoded selector codebook.
    pub selectors: Vec<Selector>,
    /// Model for the per-2x2-group endpoint predictor symbols.
    pub endpoint_pred_model: HuffmanDecodingTable,
    /// Model for endpoint index deltas.
    pub delta_endpoint_model: HuffmanDecodingTable,
    /// Model for selector symbols (codebook indices, history references, and
    /// the RLE escape).
    pub selector_model: HuffmanDecodingTable,
    /// Model for selector-history RLE run lengths.
    pub selector_history_buf_rle_model: HuffmanDecodingTable,
    /// Capacity of the selector history buffer used during slice decode.
    pub selector_history_buf_size: u32,
}

impl Etc1sTranscoder {
    /// An empty transcoder. Call [`Self::decode_palettes`] and
    /// [`Self::decode_tables`] to populate the codebooks and slice models before
    /// transcoding.
    pub fn new() -> Self {
        Self::default()
    }

    /// Decompress the endpoint and selector codebooks from their two
    /// compressed streams.
    pub fn decode_palettes(
        &mut self,
        num_endpoints: u32,
        endpoints_data: &[u8],
        num_selectors: u32,
        selectors_data: &[u8],
    ) -> bool {
        let mut sym = BitwiseDecoder::new(endpoints_data);
        let (mut m0, mut m1, mut m2, mut im) = (
            HuffmanDecodingTable::new(),
            HuffmanDecodingTable::new(),
            HuffmanDecodingTable::new(),
            HuffmanDecodingTable::new(),
        );
        if !sym.read_huffman_table(&mut m0)
            || !sym.read_huffman_table(&mut m1)
            || !sym.read_huffman_table(&mut m2)
            || !sym.read_huffman_table(&mut im)
        {
            return false;
        }
        if !m0.is_valid() || !m1.is_valid() || !m2.is_valid() || !im.is_valid() {
            return false;
        }

        let grayscale = sym.get_bits(1) != 0;
        self.endpoints = vec![Endpoint::default(); num_endpoints as usize];
        let mut prev_color5 = Color32::new(16, 16, 16, 0);
        let mut prev_inten = 0u32;

        for e in self.endpoints.iter_mut() {
            let inten_delta = sym.decode_huffman(&im);
            e.inten5 = ((inten_delta + prev_inten) & 7) as u8;
            prev_inten = e.inten5 as u32;

            let nc = if grayscale { 1 } else { 3 };
            for c in 0..nc {
                let prev = prev_color5[c] as i32;
                let delta = if prev <= COLOR5_PAL0_PREV_HI {
                    sym.decode_huffman(&m0)
                } else if prev <= COLOR5_PAL1_PREV_HI {
                    sym.decode_huffman(&m1)
                } else {
                    sym.decode_huffman(&m2)
                };
                let v = ((prev + delta as i32) & 31) as u8;
                e.color5[c] = v;
                prev_color5[c] = v;
            }
            if grayscale {
                e.color5[1] = e.color5[0];
                e.color5[2] = e.color5[0];
            }
        }
        if sym.overrun() {
            return false;
        }

        // selector codebook stream
        let mut sym = BitwiseDecoder::new(selectors_data);
        self.selectors = vec![Selector::default(); num_selectors as usize];

        if sym.get_bits(1) == 1 {
            return false; // global selector codebooks unsupported
        }
        if sym.get_bits(1) == 1 {
            return false; // hybrid selector codebooks unsupported
        }
        let used_raw = sym.get_bits(1) == 1;

        if used_raw {
            for s in self.selectors.iter_mut() {
                for j in 0..4u32 {
                    let cur = sym.get_bits(8);
                    for k in 0..4u32 {
                        s.set_selector(k, j, (cur >> (k * 2)) & 3);
                    }
                }
            }
        } else {
            let mut dm = HuffmanDecodingTable::new();
            if !sym.read_huffman_table(&mut dm) {
                return false;
            }
            if num_selectors > 1 && !dm.is_valid() {
                return false;
            }
            let mut prev_bytes = [0u8; 4];
            for (i, s) in self.selectors.iter_mut().enumerate() {
                if i == 0 {
                    for j in 0..4u32 {
                        let cur = sym.get_bits(8);
                        prev_bytes[j as usize] = cur as u8;
                        for k in 0..4u32 {
                            s.set_selector(k, j, (cur >> (k * 2)) & 3);
                        }
                    }
                    continue;
                }
                for j in 0..4u32 {
                    let delta_byte = sym.decode_huffman(&dm);
                    let cur = delta_byte ^ prev_bytes[j as usize] as u32;
                    prev_bytes[j as usize] = cur as u8;
                    for k in 0..4u32 {
                        s.set_selector(k, j, (cur >> (k * 2)) & 3);
                    }
                }
            }
        }

        !sym.overrun()
    }

    /// Decode a slice into per-block `(endpoint_index, selector_index)` pairs in
    /// block order (`block_x + block_y * num_blocks_x`). This is the
    /// format-independent core (endpoint-prediction + selector-history state
    /// machine). `None` on a corrupt stream.
    fn decode_slice_indices(
        &self,
        slice_data: &[u8],
        num_blocks_x: u32,
        num_blocks_y: u32,
    ) -> Option<Vec<(u16, u16)>> {
        let total_blocks = num_blocks_x.checked_mul(num_blocks_y)?;
        if self.endpoints.is_empty() || self.selectors.is_empty() {
            return None;
        }
        let n_end = self.endpoints.len() as u32;
        let n_sel = self.selectors.len() as u32;

        let mut sym = BitwiseDecoder::new(slice_data);
        let mut selector_history_buf =
            ApproxMoveToFront::new(self.selector_history_buf_size as usize);
        let mut cur_selector_rle_count = 0u32;

        // Per-row endpoint-prediction state: (pred_bits, endpoint_index).
        let mut preds: [Vec<(u8, u16)>; 2] = [
            vec![(0u8, 0u16); num_blocks_x as usize],
            vec![(0u8, 0u16); num_blocks_x as usize],
        ];

        let mut cur_pred_bits = 0u32;
        let mut prev_endpoint_pred_sym = 0u32;
        let mut endpoint_pred_repeat_count = 0u32;
        let mut prev_endpoint_index = 0u32;

        let selector_rle_sym = self.selector_history_buf_size + n_sel;

        let mut indices = vec![(0u16, 0u16); total_blocks as usize];

        for block_y in 0..num_blocks_y {
            // pikna: a truncated stream is an error here, not a run of blocks
            // decoded from made-up zero bits (see `BitwiseDecoder::overrun`)
            if sym.overrun() {
                return None;
            }
            let cur = (block_y & 1) as usize;
            for block_x in 0..num_blocks_x {
                let bx = block_x as usize;

                // Decode endpoint index predictor symbols.
                if block_x & 1 == 0 {
                    if block_y & 1 == 0 {
                        if endpoint_pred_repeat_count != 0 {
                            endpoint_pred_repeat_count -= 1;
                            cur_pred_bits = prev_endpoint_pred_sym;
                        } else {
                            cur_pred_bits = sym.decode_huffman(&self.endpoint_pred_model);
                            if cur_pred_bits == ENDPOINT_PRED_REPEAT_LAST_SYMBOL {
                                // 32-bit wrap-around, as in the reference decoder
                                endpoint_pred_repeat_count = sym
                                    .decode_vlc(ENDPOINT_PRED_COUNT_VLC_BITS)
                                    .wrapping_add(ENDPOINT_PRED_MIN_REPEAT_COUNT)
                                    .wrapping_sub(1);
                                cur_pred_bits = prev_endpoint_pred_sym;
                            } else {
                                prev_endpoint_pred_sym = cur_pred_bits;
                            }
                        }
                        preds[cur ^ 1][bx].0 = (cur_pred_bits >> 4) as u8;
                    } else {
                        cur_pred_bits = preds[cur][bx].0 as u32;
                    }
                }

                let pred = cur_pred_bits & 3;
                cur_pred_bits >>= 2;

                let endpoint_index = match pred {
                    0 => {
                        if block_x == 0 {
                            return None;
                        }
                        prev_endpoint_index
                    }
                    1 => {
                        if block_y == 0 {
                            return None;
                        }
                        preds[cur ^ 1][bx].1 as u32
                    }
                    2 => {
                        if block_x == 0 || block_y == 0 {
                            return None;
                        }
                        preds[cur ^ 1][bx - 1].1 as u32
                    }
                    _ => {
                        let delta = sym.decode_huffman(&self.delta_endpoint_model);
                        let mut ei = delta + prev_endpoint_index;
                        if ei >= n_end {
                            ei -= n_end;
                        }
                        ei
                    }
                };
                preds[cur][bx].1 = endpoint_index as u16;
                prev_endpoint_index = endpoint_index;

                // Decode selector index.
                let mut selector_sym: u32;
                if cur_selector_rle_count > 0 {
                    cur_selector_rle_count -= 1;
                    selector_sym = n_sel;
                } else {
                    selector_sym = sym.decode_huffman(&self.selector_model);
                    if selector_sym == selector_rle_sym {
                        let run_sym = sym.decode_huffman(&self.selector_history_buf_rle_model);
                        cur_selector_rle_count =
                            if run_sym == SELECTOR_HISTORY_BUF_RLE_COUNT_TOTAL - 1 {
                                sym.decode_vlc(7)
                                    .wrapping_add(SELECTOR_HISTORY_BUF_RLE_COUNT_THRESH)
                            } else {
                                run_sym + SELECTOR_HISTORY_BUF_RLE_COUNT_THRESH
                            };
                        if cur_selector_rle_count > total_blocks {
                            return None;
                        }
                        selector_sym = n_sel;
                        cur_selector_rle_count = cur_selector_rle_count.wrapping_sub(1);
                    }
                }

                let selector_index = if selector_sym >= n_sel {
                    let hbi = (selector_sym - n_sel) as usize;
                    if hbi >= selector_history_buf.size() {
                        return None;
                    }
                    let si = selector_history_buf.get(hbi) as u32;
                    if hbi != 0 {
                        selector_history_buf.use_index(hbi);
                    }
                    si
                } else {
                    if self.selector_history_buf_size != 0 {
                        selector_history_buf.add(selector_sym as i32);
                    }
                    selector_sym
                };

                if endpoint_index >= n_end || selector_index >= n_sel {
                    return None;
                }

                indices[(block_x + block_y * num_blocks_x) as usize] =
                    (endpoint_index as u16, selector_index as u16);
            }
        }

        if sym.overrun() {
            return None;
        }
        Some(indices)
    }

    /// Transcode a color slice (and, if given, the paired alpha slice) to
    /// RGBA32, written into `out` (exactly `width * height * 4` bytes, row
    /// pitch = width): each block's four candidate colors are indexed by its
    /// per-texel selectors. Without an alpha slice the alpha is 255; with one,
    /// the A channel is the alpha slice's grayscale (green channel) values.
    #[allow(clippy::too_many_arguments)]
    pub fn transcode_rgba32(
        &self,
        rgb_slice: &[u8],
        alpha_slice: Option<&[u8]>,
        num_blocks_x: u32,
        num_blocks_y: u32,
        width: u32,
        height: u32,
        out: &mut [u8],
    ) -> Option<()> {
        let want = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))?;
        if out.len() != want || num_blocks_x == 0 {
            return None;
        }
        let indices = self.decode_slice_indices(rgb_slice, num_blocks_x, num_blocks_y)?;
        out.fill(0);
        for (b, &(ei, si)) in indices.iter().enumerate() {
            let block_x = b as u32 % num_blocks_x;
            let block_y = b as u32 / num_blocks_x;
            let ep = &self.endpoints[ei as usize];
            let sel = &self.selectors[si as usize];
            let colors = get_block_colors5(ep.color5, ep.inten5 as u32);

            let max_x = (width as i64 - block_x as i64 * 4).clamp(0, 4) as u32;
            let max_y = (height as i64 - block_y as i64 * 4).clamp(0, 4) as u32;
            for y in 0..max_y {
                let s = sel.selectors[y as usize] as u32;
                for x in 0..max_x {
                    let c = colors[((s >> (x * 2)) & 3) as usize];
                    let px = ((block_x * 4 + x) as usize
                        + (block_y * 4 + y) as usize * width as usize)
                        * 4;
                    out[px] = c.r();
                    out[px + 1] = c.g();
                    out[px + 2] = c.b();
                    out[px + 3] = 255;
                }
            }
        }

        let Some(alpha_slice) = alpha_slice else {
            return Some(());
        };
        let alpha = self.decode_slice_indices(alpha_slice, num_blocks_x, num_blocks_y)?;
        for (b, &(aei, asi)) in alpha.iter().enumerate() {
            let block_x = b as u32 % num_blocks_x;
            let block_y = b as u32 / num_blocks_x;
            let ep = &self.endpoints[aei as usize];
            let sel = &self.selectors[asi as usize];
            let acolors = get_block_colors5_g(ep.color5, ep.inten5 as u32);
            let max_x = (width as i64 - block_x as i64 * 4).clamp(0, 4) as u32;
            let max_y = (height as i64 - block_y as i64 * 4).clamp(0, 4) as u32;
            for y in 0..max_y {
                let s = sel.selectors[y as usize] as u32;
                for x in 0..max_x {
                    let a = acolors[((s >> (x * 2)) & 3) as usize] as u8;
                    let px = ((block_x * 4 + x) as usize
                        + (block_y * 4 + y) as usize * width as usize)
                        * 4;
                    out[px + 3] = a;
                }
            }
        }
        Some(())
    }

    /// Read the four slice-decode Huffman models plus the selector history
    /// buffer size.
    pub fn decode_tables(&mut self, table_data: &[u8]) -> bool {
        let mut sym = BitwiseDecoder::new(table_data);
        if !sym.read_huffman_table(&mut self.endpoint_pred_model)
            || self.endpoint_pred_model.code_sizes.is_empty()
        {
            return false;
        }
        if !sym.read_huffman_table(&mut self.delta_endpoint_model)
            || self.delta_endpoint_model.code_sizes.is_empty()
        {
            return false;
        }
        if !sym.read_huffman_table(&mut self.selector_model)
            || self.selector_model.code_sizes.is_empty()
        {
            return false;
        }
        if !sym.read_huffman_table(&mut self.selector_history_buf_rle_model)
            || self.selector_history_buf_rle_model.code_sizes.is_empty()
        {
            return false;
        }
        self.selector_history_buf_size = sym.get_bits(13);
        self.selector_history_buf_size != 0 && !sym.overrun()
    }
}
