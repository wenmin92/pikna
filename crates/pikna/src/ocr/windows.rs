//! Built-in Windows text recognition via native WinRT (`Windows.Media.Ocr`).
//!
//! Calls `Windows.Media.Ocr` directly in-process on an in-memory `SoftwareBitmap` using the
//! existing `windows` crate (zero `unsafe`, zero temporary PNG files, zero PowerShell 5.1 helper
//! subprocess). Operations run on a dedicated worker thread so WinRT stays on an implicit MTA
//! thread and never deadlocks if the caller runs on an STA thread.

// Compiled on non-Windows targets as well so unit tests for the pure helpers always run.
#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::atomic::AtomicBool;
#[cfg(windows)]
use std::sync::atomic::Ordering;

use pikna_raster::Bitmap;

use super::tiles::Tile;
use super::{Error, Languages, Output, Rect};
use crate::i18n::{list_sep, n_, tr, tr_fmt, Msg};

/// Human-readable engine name (resolved through [`Msg::tr`]).
pub const NAME: Msg = n_("Windows 自带的识别");

/// Maximum number of language passes per image (each engine recognizes one language at a time).
const MAX_PASSES: usize = 3;

/// Match BCP-47 tags loosely: `"zh"` matches `"zh-Hans-CN"` and `"zh-Hans"`, not `"zh-Hant"`.
fn same_language(want: &str, have: &str) -> bool {
    let w = want.to_ascii_lowercase();
    let h = have.to_ascii_lowercase();
    if w.is_empty() || h.is_empty() {
        return false;
    }
    h == w
        || h.strip_prefix(&w).is_some_and(|rest| rest.starts_with('-'))
        || w.strip_prefix(&h).is_some_and(|rest| rest.starts_with('-'))
}

/// Choose up to [`MAX_PASSES`] unique indices into `available` matching `wanted` (or `profile`
/// when `wanted` is empty), preserving priority order.
fn pick_language_indices(
    available: &[(String, String)],
    wanted: &[String],
    profile: &[String],
) -> Vec<usize> {
    let source = if wanted.is_empty() { profile } else { wanted };
    let mut picked = Vec::new();
    for raw in source {
        if picked.len() >= MAX_PASSES {
            break;
        }
        let tag = raw.trim();
        if tag.is_empty() {
            continue;
        }
        if let Some(idx) = available
            .iter()
            .position(|(have, _)| same_language(tag, have))
        {
            if !picked.contains(&idx) {
                picked.push(idx);
            }
        }
    }
    picked
}

/// Normalize control whitespace (tabs and newlines) into single spaces.
fn clean_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_sep = false;
    for ch in text.chars() {
        if matches!(ch, '\t' | '\r' | '\n') {
            if !in_sep {
                out.push(' ');
                in_sep = true;
            }
        } else {
            out.push(ch);
            in_sep = false;
        }
    }
    out
}

/// Convert a floating-point rectangle into a clamped pixel [`Rect`] with minimum size `1×1`.
fn box_to_rect(x: f32, y: f32, w: f32, h: f32) -> Option<Rect> {
    if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
        return None;
    }
    let to_px = |v: f64| v.round().clamp(-1e9, 1e9) as i32;
    Some(Rect {
        x: to_px(f64::from(x)),
        y: to_px(f64::from(y)),
        w: to_px(f64::from(w)).max(1),
        h: to_px(f64::from(h)).max(1),
    })
}

/// Union bounding rectangle over a slice of `(x, y, w, h)` word boxes.
fn words_union_rect(raw_boxes: &[(f32, f32, f32, f32)]) -> Option<Rect> {
    let mut left = f32::INFINITY;
    let mut top = f32::INFINITY;
    let mut right = f32::NEG_INFINITY;
    let mut bottom = f32::NEG_INFINITY;
    for &(x, y, w, h) in raw_boxes {
        if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
            continue;
        }
        left = left.min(x);
        top = top.min(y);
        right = right.max(x + w);
        bottom = bottom.max(y + h);
    }
    if !left.is_finite() || !top.is_finite() || !right.is_finite() || !bottom.is_finite() {
        return None;
    }
    box_to_rect(left, top, (right - left).max(0.0), (bottom - top).max(0.0))
}

/// Explain what languages were requested, which are installed, and how to install more.
fn no_language(wanted: &[String], installed: &str) -> String {
    let want = if wanted.is_empty() {
        tr("你的 Windows 语言列表里的语言").to_string()
    } else {
        wanted.join(list_sep())
    };
    let have = if installed.is_empty() {
        tr("现在一种也没有").to_string()
    } else {
        tr_fmt!("现在有：{}", installed.replace(',', list_sep()))
    };
    tr_fmt!(
        "Windows 里没有装“{want}”的文字识别（{have}）。\
         到“设置 → 时间和语言 → 语言和区域”添加这种语言，并勾上它的“光学字符识别”（OCR）功能；\
         或者把设置 ocr.languages 改成已有的语言，也可以装 tesseract 来识别",
        want = want,
        have = have
    )
}

#[cfg(windows)]
mod imp {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::time::{Duration, Instant};

    use pikna_raster::Bitmap;
    use windows::core::{self, HSTRING};
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::{OcrEngine, OcrResult};
    use windows::Storage::Streams::DataWriter;
    use windows::System::UserProfile::GlobalizationPreferences;

    use super::super::merge::{self, Pass};
    use super::super::tiles::{self, Tile};
    use super::super::{exec, Error, Languages, Line, Output, Word};
    use super::{
        box_to_rect, clean_text, no_language, pick_language_indices, words_union_rect, NAME,
    };
    use crate::i18n::{list_sep, tr_fmt};

    const POLL_INTERVAL: Duration = Duration::from_millis(50);

    fn win_err(err: core::Error) -> Error {
        Error::Failed(tr_fmt!(
            "{engine}出了错：{why}",
            engine = NAME.tr(),
            why = err.to_string()
        ))
    }

    fn software_bitmap_of(bmp: &Bitmap) -> Result<SoftwareBitmap, Error> {
        let width = i32::try_from(bmp.w).map_err(|_| {
            Error::Failed(tr_fmt!(
                "{engine}出了错：{why}",
                engine = NAME.tr(),
                why = "image width overflow"
            ))
        })?;
        let height = i32::try_from(bmp.h).map_err(|_| {
            Error::Failed(tr_fmt!(
                "{engine}出了错：{why}",
                engine = NAME.tr(),
                why = "image height overflow"
            ))
        })?;
        let mut bgra = Vec::with_capacity(bmp.px.len() * 4);
        for &px in &bmp.px {
            let a = (px >> 24) as u8;
            let r = (px >> 16) as u8;
            let g = (px >> 8) as u8;
            let b = px as u8;
            bgra.extend_from_slice(&[b, g, r, a]);
        }
        let writer = DataWriter::new().map_err(win_err)?;
        writer.WriteBytes(&bgra).map_err(win_err)?;
        let buffer = writer.DetachBuffer().map_err(win_err)?;
        SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
            &buffer,
            BitmapPixelFormat::Bgra8,
            width,
            height,
            BitmapAlphaMode::Premultiplied,
        )
        .map_err(win_err)
    }

    fn available_languages() -> Result<Vec<(String, String, Language)>, Error> {
        let list = OcrEngine::AvailableRecognizerLanguages().map_err(win_err)?;
        let count = list.Size().map_err(win_err)?;
        let mut out = Vec::with_capacity(count as usize);
        for i in 0..count {
            let lang = list.GetAt(i).map_err(win_err)?;
            let tag = lang.LanguageTag().map_err(win_err)?.to_string();
            let name = lang.DisplayName().map_err(win_err)?.to_string();
            out.push((tag, name, lang));
        }
        Ok(out)
    }

    fn profile_languages() -> Vec<String> {
        let Ok(list) = GlobalizationPreferences::Languages() else {
            return Vec::new();
        };
        let Ok(count) = list.Size() else {
            return Vec::new();
        };
        (0..count)
            .filter_map(|i| list.GetAt(i).ok().map(|s| s.to_string()))
            .collect()
    }

    fn extract_lines(result: &OcrResult) -> Result<Vec<Line>, Error> {
        let lines = result.Lines().map_err(win_err)?;
        let line_count = lines.Size().map_err(win_err)?;
        let mut out = Vec::with_capacity(line_count as usize);
        for li in 0..line_count {
            let ocr_line = lines.GetAt(li).map_err(win_err)?;
            let ocr_words = ocr_line.Words().map_err(win_err)?;
            let word_count = ocr_words.Size().map_err(win_err)?;
            if word_count == 0 {
                continue;
            }
            let mut words = Vec::with_capacity(word_count as usize);
            let mut raw_boxes = Vec::with_capacity(word_count as usize);
            for wi in 0..word_count {
                let w = ocr_words.GetAt(wi).map_err(win_err)?;
                let br = w.BoundingRect().map_err(win_err)?;
                let Some(rect) = box_to_rect(br.X, br.Y, br.Width, br.Height) else {
                    continue;
                };
                let text = clean_text(&w.Text().map_err(win_err)?.to_string());
                raw_boxes.push((br.X, br.Y, br.Width, br.Height));
                words.push(Word { text, rect });
            }
            let Some(rect) = words_union_rect(&raw_boxes) else {
                continue;
            };
            let text = clean_text(&ocr_line.Text().map_err(win_err)?.to_string());
            out.push(Line { text, rect, words });
        }
        Ok(out)
    }

    pub fn languages(cancel: &AtomicBool) -> Result<Languages, Error> {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let avail = available_languages()?;
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        Ok(avail
            .into_iter()
            .map(|(tag, name, _)| (tag, name))
            .collect())
    }

    pub fn recognize(
        bitmap: &Bitmap,
        wanted: &[String],
        cancel: &AtomicBool,
    ) -> Result<(Vec<Tile>, Output), Error> {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        // Recognition engines ignore alpha: flatten onto white so dark text stays legible.
        let flattened;
        let opaque: &Bitmap = if bitmap.opaque {
            bitmap
        } else {
            flattened = bitmap.flattened(0xFF_FFFF);
            &flattened
        };
        let max_dim = OcrEngine::MaxImageDimension()
            .ok()
            .map(|d| d as usize)
            .unwrap_or(4096)
            .clamp(1024, tiles::MAX_SIDE);
        let plan = tiles::plan_with(opaque.w, opaque.h, max_dim, tiles::OVERLAP);

        let avail = available_languages()?;
        let avail_pairs: Vec<(String, String)> = avail
            .iter()
            .map(|(t, n, _)| (t.clone(), n.clone()))
            .collect();
        let profile = if wanted.is_empty() {
            profile_languages()
        } else {
            Vec::new()
        };
        let indices = pick_language_indices(&avail_pairs, wanted, &profile);

        let mut engines: Vec<(String, String, OcrEngine)> = Vec::new();
        for idx in indices {
            let (tag, name, lang) = &avail[idx];
            if let Ok(engine) = OcrEngine::TryCreateFromLanguage(lang) {
                let actual_tag = engine
                    .RecognizerLanguage()
                    .and_then(|l| l.LanguageTag())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|_| tag.clone());
                let actual_name = engine
                    .RecognizerLanguage()
                    .and_then(|l| l.DisplayName())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|_| name.clone());
                if !engines.iter().any(|(t, _, _)| t == &actual_tag) {
                    engines.push((actual_tag, actual_name, engine));
                }
            }
        }
        if engines.is_empty() && wanted.is_empty() {
            let fallback = OcrEngine::TryCreateFromUserProfileLanguages()
                .ok()
                .or_else(|| {
                    avail
                        .first()
                        .and_then(|(tag, _, _)| {
                            Language::CreateLanguage(&HSTRING::from(tag.as_str())).ok()
                        })
                        .and_then(|lang| OcrEngine::TryCreateFromLanguage(&lang).ok())
                });
            if let Some(engine) = fallback {
                let tag = engine
                    .RecognizerLanguage()
                    .and_then(|l| l.LanguageTag())
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                let name = engine
                    .RecognizerLanguage()
                    .and_then(|l| l.DisplayName())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|_| tag.clone());
                engines.push((tag, name, engine));
            }
        }
        if engines.is_empty() {
            let installed = avail
                .iter()
                .map(|(t, _, _)| t.as_str())
                .collect::<Vec<_>>()
                .join(",");
            return Err(Error::Unavailable(no_language(wanted, &installed)));
        }

        let timeout = exec::timeout_for(plan.len() * engines.len());
        let timeout_secs = timeout.as_secs();
        let deadline = Instant::now() + timeout;
        let language = engines
            .iter()
            .map(|(_, name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(list_sep());

        let mut tile_lines = Vec::with_capacity(plan.len());
        for tile in &plan {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let cropped;
            let part: &Bitmap = if tile.w == opaque.w && tile.h == opaque.h {
                opaque
            } else {
                cropped = opaque
                    .cropped(tile.x, tile.y, tile.w, tile.h)
                    .ok_or_else(|| Error::Failed("failed to crop OCR tile".to_string()))?;
                &cropped
            };
            let sb = software_bitmap_of(part)?;
            let mut passes = Vec::with_capacity(engines.len());
            for (tag, _, engine) in &engines {
                if cancel.load(Ordering::Relaxed) {
                    return Err(Error::Cancelled);
                }
                let op = engine.RecognizeAsync(&sb).map_err(win_err)?;
                let (tx, rx) = mpsc::channel();
                op.when(move |res| {
                    let _ = tx.send(res);
                })
                .map_err(win_err)?;
                let result = loop {
                    if cancel.load(Ordering::Relaxed) {
                        let _ = op.Cancel();
                        return Err(Error::Cancelled);
                    }
                    let now = Instant::now();
                    if now >= deadline {
                        let _ = op.Cancel();
                        return Err(Error::Failed(tr_fmt!(
                            "识别用了太久（超过 {} 秒），已经停掉",
                            timeout_secs
                        )));
                    }
                    let wait = (deadline - now).min(POLL_INTERVAL);
                    match rx.recv_timeout(wait) {
                        Ok(res) => break res.map_err(win_err)?,
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => {
                            return Err(Error::Failed(tr_fmt!(
                                "{engine}出了错：{why}",
                                engine = NAME.tr(),
                                why = "WinRT async operation dropped"
                            )));
                        }
                    }
                };
                passes.push(Pass {
                    tag: tag.clone(),
                    lines: extract_lines(&result)?,
                });
            }
            let _ = sb.Close();
            tile_lines.push(merge::combine(passes));
        }

        Ok((
            plan,
            Output {
                language,
                tiles: tile_lines,
            },
        ))
    }
}

/// Recognize text in `bitmap` using Windows' built-in WinRT OCR engine on a dedicated MTA thread.
#[cfg(windows)]
pub fn recognize(
    bitmap: &Bitmap,
    wanted: &[String],
    cancel: &AtomicBool,
) -> Result<(Vec<Tile>, Output), Error> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    let wanted = wanted.to_vec();
    std::thread::scope(|s| {
        s.spawn(|| imp::recognize(bitmap, &wanted, cancel))
            .join()
            .unwrap_or_else(|_| {
                Err(Error::Failed(tr_fmt!(
                    "{engine}出了错：{why}",
                    engine = NAME.tr(),
                    why = "worker thread panicked"
                )))
            })
    })
}

/// List installed Windows OCR recognition languages as `(bcp47_tag, display_name)` pairs.
#[cfg(windows)]
pub fn languages(cancel: &AtomicBool) -> Result<Languages, Error> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    std::thread::scope(|s| {
        s.spawn(|| imp::languages(cancel))
            .join()
            .unwrap_or_else(|_| {
                Err(Error::Failed(tr_fmt!(
                    "{engine}出了错：{why}",
                    engine = NAME.tr(),
                    why = "worker thread panicked"
                )))
            })
    })
}

#[cfg(not(windows))]
pub fn recognize(
    _bitmap: &Bitmap,
    _wanted: &[String],
    _cancel: &AtomicBool,
) -> Result<(Vec<Tile>, Output), Error> {
    Err(Error::Unavailable(
        tr("这个系统没有自带的文字识别，请安装 tesseract").to_string(),
    ))
}

#[cfg(not(windows))]
pub fn languages(_cancel: &AtomicBool) -> Result<Languages, Error> {
    Err(Error::Unavailable(
        tr("这个系统没有自带的文字识别，请安装 tesseract").to_string(),
    ))
}

#[cfg(test)]
mod tests;
