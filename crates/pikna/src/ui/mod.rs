//! Interface rendering layer: re-exports the standalone window-system-agnostic
//! [`pikna_ui`] crate alongside image-viewer-specific screens (`gallery`, `strip`,
//! `navigator`, `sheet`, `toolbar`, `welcome`).

pub use pikna_ui::{
    canvas, color, form, hints, icons, menu, modal, overlay, popover, status, text, theme,
};

pub mod gallery;
pub mod navigator;
pub mod sheet;
pub mod strip;
pub mod toolbar;
pub mod welcome;

/// Adapt [`pikna_ui::text::Text`] to the annotation core's `TextRaster` trait.
impl crate::annotate::TextRaster for text::Text {
    fn set_font_family(&mut self, family: text::FontFamily) {
        self.set_gray_family(family);
    }

    fn rasterize(&mut self, s: &str, size: u32) -> Option<(Vec<u8>, usize, usize, i32, i32)> {
        let mask = self.mask(s, size)?;
        Some((mask.coverage, mask.w, mask.h, mask.x, mask.y))
    }

    fn text_advance(&mut self, s: &str, size: u32) -> f64 {
        f64::from(self.width(s, size))
    }

    fn line_step(&mut self, size: u32) -> f64 {
        f64::from(self.line_height(size))
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::fs::File;
    use std::io::BufWriter;

    use pikna_raster::LineStyle;

    use super::*;
    use crate::ui::form::{Button, DropVisual, Field, Fmt, Form, Role, Seg};
    use crate::ui::hints::HintItem;
    use crate::ui::icons::Icon;
    use crate::ui::menu::{Menu, MenuEntry};
    use crate::ui::overlay::Tone;
    use crate::ui::popover::PopupSpec;
    use crate::ui::status::Line as StatusLine;

    fn blit_sub(
        dst: &mut [u32],
        dst_w: usize,
        src: &[u32],
        sw: usize,
        sh: usize,
        dx: usize,
        dy: usize,
    ) {
        for y in 0..sh {
            let di = (dy + y) * dst_w + dx;
            let si = y * sw;
            dst[di..di + sw].copy_from_slice(&src[si..si + sw]);
        }
    }

    fn blit_rect(
        dst: &mut [u32],
        dst_w: usize,
        src: &[u32],
        src_w: usize,
        r: form::layout::Rect,
        dx: usize,
        dy: usize,
    ) {
        let rw = r.w.max(0) as usize;
        let rh = r.h.max(0) as usize;
        let sx = r.x.max(0) as usize;
        let sy = r.y.max(0) as usize;
        for y in 0..rh {
            let di = (dy + y) * dst_w + dx;
            let si = (sy + y) * src_w + sx;
            dst[di..di + rw].copy_from_slice(&src[si..si + rw]);
        }
    }

    fn render_theme_column(
        t: &theme::Theme,
        text: &mut text::Text,
        col_w: usize,
        col_h: usize,
    ) -> Vec<u32> {
        let em = 14u32;
        let mut col = vec![t.chrome_bg; col_w * col_h];

        // 1. Flush toolbar strip Row 1 + Row 2
        let mut row1 = Form::new(
            "",
            vec![Field::segments(
                "",
                vec![
                    Seg::Icons {
                        icons: vec![
                            Icon::Pen,
                            Icon::Marker,
                            Icon::Mosaic,
                            Icon::TextT,
                            Icon::Magnifier,
                        ],
                        names: vec![
                            "Pen".into(),
                            "Marker".into(),
                            "Mosaic".into(),
                            "Text".into(),
                            "Zoom".into(),
                        ],
                        selected: Some(2),
                    },
                    Seg::Sep,
                    Seg::Actions {
                        icons: vec![Icon::Undo, Icon::Save, Icon::More],
                        ids: vec!["undo", "save", "more"],
                        names: vec!["Undo".into(), "Save".into(), "More".into()],
                        enabled: vec![true, true, true],
                    },
                ],
            )],
        );
        let strip_w = col_w - 32;
        row1.set_strip(true);
        row1.set_dock(0.0);
        row1.layout(strip_w as i32, 36, em);
        let mut r1buf = vec![t.chrome_bg; strip_w * 36];
        {
            let mut c = canvas::Canvas::with_theme(&mut r1buf, strip_w, 36, t);
            row1.draw(&mut c, text, em);
        }
        blit_sub(&mut col, col_w, &r1buf, strip_w, 36, 16, 14);

        let mut row2 = Form::new(
            "",
            vec![Field::segments(
                "",
                vec![
                    Seg::SizeDots {
                        values: vec![2, 5, 10, 20],
                        max_val: 20,
                        selected: Some(1),
                        names: vec!["2".into(), "5".into(), "10".into(), "20".into()],
                    },
                    Seg::Sep,
                    Seg::Dropdown {
                        visual: DropVisual::LineStyle(LineStyle::Dashed),
                        id: "line_style",
                        name: "Line".into(),
                        open: false,
                        width_em: 3.4,
                    },
                    Seg::Sep,
                    Seg::InlineSlider {
                        id: "strength",
                        name: "Strength".into(),
                        min: 1.0,
                        max: 20.0,
                        step: 1.0,
                        value: 8.0,
                        shown: "8".into(),
                        square_thumb: false,
                    },
                ],
            )],
        );
        row2.set_strip(true);
        row2.set_dock(0.0);
        row2.layout(strip_w as i32, 36, em);
        let mut r2buf = vec![t.chrome_bg; strip_w * 36];
        {
            let mut c = canvas::Canvas::with_theme(&mut r2buf, strip_w, 36, t);
            row2.draw(&mut c, text, em);
        }
        blit_sub(&mut col, col_w, &r2buf, strip_w, 36, 16, 54);

        // 2. OutputMenu & DropList popovers
        let out_spec = PopupSpec::OutputMenu {
            anchor_id: "more",
            title: "Output:".into(),
            shadow_label: "Shadow".into(),
            border_label: "Border".into(),
            shadow_on: true,
            shadow_px: 32,
            shadow_color: 0xFF80_8080, // theme: semantic
            border_on: true,
            border_px: 1,
            border_color: 0xFF00_0000, // theme: semantic
            picking_color: 0,
        };
        let (ow, oh) = out_spec.size(em, 68);
        let mut obuf = vec![t.chrome_bg; ow as usize * oh as usize];
        {
            let mut c = canvas::Canvas::with_theme(&mut obuf, ow as usize, oh as usize, t);
            out_spec.paint(&mut c, text, em, Some((ow as i32 / 2, 34)));
        }
        blit_sub(&mut col, col_w, &obuf, ow as usize, oh as usize, 16, 102);

        let drop_spec = PopupSpec::DropList {
            anchor_id: "line_style",
            items: vec![
                DropVisual::LineStyle(LineStyle::Solid),
                DropVisual::LineStyle(LineStyle::Dashed),
                DropVisual::LineStyle(LineStyle::Dotted),
            ],
            selected: 1,
            scroll: 0,
        };
        let (dw, dh) = drop_spec.size(em, 68);
        let mut dbuf = vec![t.chrome_bg; dw as usize * dh as usize];
        {
            let mut c = canvas::Canvas::with_theme(&mut dbuf, dw as usize, dh as usize, t);
            drop_spec.paint(&mut c, text, em, None);
        }
        blit_sub(&mut col, col_w, &dbuf, dw as usize, dh as usize, 194, 102);

        // 3. Standard Form panel (full width, unclipped)
        let mut form = Form::new(
            "Settings",
            vec![
                Field::slider("Level", 0.0, 100.0, 1.0, 58.0, Fmt::Percent),
                Field::check("Preview", true),
                Field::buttons(vec![
                    Button::new("cancel", "Cancel", Role::Cancel),
                    Button::new("ok", "OK", Role::Primary),
                ]),
            ],
        );
        form.layout(col_w as i32, 260, em);
        let mut fbuf = vec![t.chrome_bg; col_w * 260];
        {
            let mut c = canvas::Canvas::with_theme(&mut fbuf, col_w, 260, t);
            form.draw(&mut c, text, em);
        }
        blit_rect(&mut col, col_w, &fbuf, col_w, form.rect(), 16, 212);

        // 4. Context Menu
        let entries = [
            MenuEntry::Item {
                id: 1,
                label: Cow::Borrowed("Copy\tCtrl+C"),
                checked: false,
                enabled: true,
            },
            MenuEntry::Item {
                id: 2,
                label: Cow::Borrowed("Pin"),
                checked: true,
                enabled: true,
            },
            MenuEntry::Separator,
            MenuEntry::Submenu {
                label: Cow::Borrowed("Export"),
                items: vec![MenuEntry::Item {
                    id: 3,
                    label: Cow::Borrowed("PNG"),
                    checked: false,
                    enabled: true,
                }],
            },
        ];
        let menu = Menu::open(&entries, (282, 102), (col_w as i32, col_h as i32), em);
        {
            let mut c = canvas::Canvas::with_theme(&mut col, col_w, col_h, t);
            menu.draw(&mut c, text, em);
        }

        // 5. Hints card + overlay info_bar + status bar (non-overlapping bands)
        let sh = status::height(em);
        let hcontent = hints::Content {
            title: "Shortcuts".into(),
            toggle_label: "Hide".into(),
            items: vec![HintItem::new("1-9", "Tool"), HintItem::new("Esc", "Exit")],
            collapsed: false,
        };
        if let Some(hlayout) = hints::layout(text, em, (col_w as i32, 92), 0, &hcontent) {
            let mut hbuf = vec![t.chrome_bg; col_w * 92];
            {
                let mut c = canvas::Canvas::with_theme(&mut hbuf, col_w, 92, t);
                hints::draw(&mut c, text, em, &hlayout, hints::Look::default());
            }
            blit_sub(
                &mut col,
                col_w,
                &hbuf,
                col_w,
                92,
                0,
                col_h - sh as usize - 134,
            );
        }

        let mut ibuf = vec![t.chrome_bg; col_w * 42];
        {
            let mut c = canvas::Canvas::with_theme(&mut ibuf, col_w, 42, t);
            overlay::info_bar(&mut c, text, em, "Consistent theme tokens", Tone::Normal);
        }
        blit_sub(
            &mut col,
            col_w,
            &ibuf,
            col_w,
            42,
            0,
            col_h - sh as usize - 42,
        );

        {
            let mut c = canvas::Canvas::with_theme(&mut col, col_w, col_h, t);
            status::draw(
                &mut c,
                text,
                em,
                (col_h as i32 - sh, col_w as i32),
                &StatusLine {
                    left: "contact-sheet.png (100%)",
                    tone: Tone::Normal,
                    right: "em=14",
                },
            );
        }
        col
    }

    #[test]
    fn contact_sheet_renders_light_and_dark_side_by_side() {
        let col_w = 480usize;
        let col_h = 560usize;
        let full_w = col_w * 2;
        let mut text = text::Text::new();
        let dark = render_theme_column(&theme::DARK, &mut text, col_w, col_h);
        let light = render_theme_column(&theme::LIGHT, &mut text, col_w, col_h);

        let dark_diff = dark.iter().filter(|&&p| p != theme::DARK.chrome_bg).count();
        let light_diff = light
            .iter()
            .filter(|&&p| p != theme::LIGHT.chrome_bg)
            .count();
        assert!(dark_diff > 1000, "dark column painted only {dark_diff} px");
        assert!(
            light_diff > 1000,
            "light column painted only {light_diff} px"
        );

        let mut sheet = vec![theme::DARK.chrome_bg; full_w * col_h];
        blit_sub(&mut sheet, full_w, &dark, col_w, col_h, 0, 0);
        blit_sub(&mut sheet, full_w, &light, col_w, col_h, col_w, 0);

        if let Some(path) = std::env::var_os("PIKNA_WRITE_CONTACT_SHEET") {
            let mut rgba = Vec::with_capacity(full_w * col_h * 4);
            for px in sheet {
                rgba.push(((px >> 16) & 0xFF) as u8);
                rgba.push(((px >> 8) & 0xFF) as u8);
                rgba.push((px & 0xFF) as u8);
                rgba.push(0xFF);
            }
            let file = File::create(path).expect("create contact sheet png");
            let mut enc = png::Encoder::new(BufWriter::new(file), full_w as u32, col_h as u32);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().expect("write png header");
            writer.write_image_data(&rgba).expect("write png data");
        }
    }
}
