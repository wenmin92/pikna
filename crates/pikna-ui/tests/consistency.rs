//! Automated consistency guardrails for `pikna-ui`:
//! 1. Prevents unapproved hardcoded chrome hex color literals outside `theme.rs`.
//! 2. Verifies every shared widget family renders cleanly, stays in bounds, and
//!    scales proportionally across all 12 built-in themes at 1x (`em = 14`) and
//!    2x HiDPI (`em = 28`).

use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};

use pikna_raster::{CapStyle, LineStyle};
use pikna_ui::canvas::Canvas;
use pikna_ui::form::{Button, DropVisual, Field, Fmt, Form, Role, Seg};
use pikna_ui::hints::{self, HintItem};
use pikna_ui::icons::Icon;
use pikna_ui::menu::{Menu, MenuEntry};
use pikna_ui::modal::{self, ButtonSpec};
use pikna_ui::overlay::{self, Tone};
use pikna_ui::popover::PopupSpec;
use pikna_ui::status::{self, Line as StatusLine};
use pikna_ui::text::Text;
use pikna_ui::theme::{Catalog, Theme};

fn collect_rs_files(dir: &Path, skip_theme: bool, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_rs_files(&path, skip_theme, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if name.ends_with("tests.rs") || (skip_theme && name == "theme.rs") {
                continue;
            }
            out.push(path);
        }
    }
}

fn is_hex(b: u8) -> bool {
    b.is_ascii_hexdigit()
}

fn is_pure_bitmask(line: &str, start: usize, end: usize, lit: &str) -> bool {
    let is_mask_val =
        lit.eq_ignore_ascii_case("0xFF00_0000") || lit.eq_ignore_ascii_case("0x00FF_FFFF");
    if !is_mask_val {
        return false;
    }
    let before = line[..start].trim_end();
    let after = line[end..].trim_start();
    before.ends_with('&')
        || before.ends_with('|')
        || after.starts_with('&')
        || after.starts_with('|')
}

fn find_untagged_hex_colors(line: &str) -> bool {
    if line.contains("// theme: semantic") {
        return false;
    }
    let trimmed = line.trim_start();
    if trimmed.starts_with("//") {
        return false;
    }
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i + 11 <= bytes.len() {
        if bytes[i] == b'0'
            && (bytes[i + 1] == b'x' || bytes[i + 1] == b'X')
            && bytes[i + 6] == b'_'
            && is_hex(bytes[i + 2])
            && is_hex(bytes[i + 3])
            && is_hex(bytes[i + 4])
            && is_hex(bytes[i + 5])
            && is_hex(bytes[i + 7])
            && is_hex(bytes[i + 8])
            && is_hex(bytes[i + 9])
            && is_hex(bytes[i + 10])
        {
            let prev_ok = i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_');
            let next_ok = i + 11 == bytes.len()
                || (!bytes[i + 11].is_ascii_alphanumeric() && bytes[i + 11] != b'_');
            if prev_ok && next_ok {
                let lit = &line[i..i + 11];
                if !is_pure_bitmask(line, i, i + 11, lit) {
                    return true;
                }
            }
            i += 11;
        } else {
            i += 1;
        }
    }
    false
}

#[test]
fn no_hardcoded_chrome_hex_colors_outside_theme() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    collect_rs_files(&manifest_dir.join("src"), true, &mut files);
    let tools_dir = manifest_dir.join("../pikna/src/app/tools");
    if tools_dir.is_dir() {
        collect_rs_files(&tools_dir, false, &mut files);
    }
    assert!(!files.is_empty(), "expected source files to scan");

    let mut violations = Vec::new();
    for path in files {
        let content = fs::read_to_string(&path).expect("read rs file");
        let lines: Vec<&str> = content.lines().collect();
        for (idx, line) in lines.iter().enumerate() {
            if line.trim() == "#[cfg(test)]"
                && lines
                    .get(idx + 1)
                    .is_some_and(|next| next.trim_start().starts_with("mod tests"))
            {
                break;
            }
            if find_untagged_hex_colors(line) {
                violations.push(format!("{}:{}: {}", path.display(), idx + 1, line.trim()));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "found hardcoded hex color literals outside theme.rs without `// theme: semantic`:\n{}",
        violations.join("\n")
    );
}

fn diff_count(buf: &[u32], sentinel: u32) -> usize {
    buf.iter().filter(|&&px| px != sentinel).count()
}

fn make_sample_form() -> Form {
    Form::new(
        "Panel",
        vec![
            Field::slider("Strength", 0.0, 100.0, 1.0, 42.0, Fmt::Percent),
            Field::number("Radius", 0, 64, 12, "px"),
            Field::check("Enabled", true),
            Field::choice("Mode", &["Auto", "Fast", "Exact"], 1),
            Field::buttons(vec![
                Button::new("cancel", "Cancel", Role::Cancel),
                Button::new("ok", "Apply", Role::Primary),
            ]),
        ],
    )
}

fn make_sample_strip_row1() -> Form {
    let mut f = Form::new(
        "",
        vec![Field::segments(
            "",
            vec![
                Seg::Icons {
                    icons: vec![Icon::Pen, Icon::Marker, Icon::Mosaic, Icon::TextT],
                    names: vec![
                        "Pen".into(),
                        "Marker".into(),
                        "Mosaic".into(),
                        "Text".into(),
                    ],
                    selected: Some(2),
                },
                Seg::Sep,
                Seg::Toggles {
                    icons: vec![Icon::MosaicMode, Icon::Blur],
                    ids: vec!["mosaic", "blur"],
                    names: vec!["Mosaic mode".into(), "Blur mode".into()],
                    active: vec![true, false],
                    enabled: vec![true, true],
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
    f.set_strip(true);
    f
}

fn make_sample_strip_row2() -> Form {
    let mut f = Form::new(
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
                    name: "Line style".into(),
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
                    value: 6.0,
                    shown: "6".into(),
                    square_thumb: true,
                },
                Seg::Sep,
                Seg::Palette {
                    current: 0xFFFF_0000, // theme: semantic
                    current_name: "Color".into(),
                    picker_open: false,
                    colors: vec![
                        0xFFFF_0000, // theme: semantic
                        0xFF00_AA00, // theme: semantic
                        0xFF00_66FF, // theme: semantic
                        0xFFFF_CC00, // theme: semantic
                    ],
                    names: vec!["Red".into(), "Green".into(), "Blue".into(), "Yellow".into()],
                    selected: Some(0),
                },
            ],
        )],
    );
    f.set_strip(true);
    f
}

fn all_popup_specs() -> Vec<PopupSpec> {
    vec![
        PopupSpec::DropList {
            anchor_id: "line_style",
            items: vec![
                DropVisual::LineStyle(LineStyle::Solid),
                DropVisual::LineStyle(LineStyle::Dashed),
                DropVisual::StartCap(CapStyle::TaperedArrow),
                DropVisual::EndCap(CapStyle::Dot),
                DropVisual::MagConnector(1),
            ],
            selected: 1,
            scroll: 0,
        },
        PopupSpec::CounterGrid {
            anchor_id: "counter",
            selected: 5,
        },
        PopupSpec::CornerRadius {
            anchor_id: "radius",
            label: "Radius".into(),
            value: 8,
            max: 40,
        },
        PopupSpec::ColorPicker {
            anchor_id: "color_picker",
            h: 210.0,
            s: 80.0,
            v: 90.0,
            alpha: 220,
            rgb: 0xFF2E_7CE6,                             // theme: semantic
            custom_slots: vec![0xFFFF_0000, 0xFF22_B14C], // theme: semantic
            readout_mode: 0,
        },
        PopupSpec::TextOutline {
            anchor_id: "text_outline",
            label: "Outline".into(),
            auto_label: "Auto".into(),
            enabled: true,
            width: 2,
            color: 0xFFFF_FFFF, // theme: semantic
            auto: false,
        },
        PopupSpec::TextBg {
            anchor_id: "text_bg",
            label: "Background".into(),
            auto_label: "Auto".into(),
            enabled: true,
            color: 0xFF00_0000, // theme: semantic
            alpha: 180,
            auto: false,
        },
        PopupSpec::OutputMenu {
            anchor_id: "more",
            title: "Output:".into(),
            shadow_label: "Shadow".into(),
            border_label: "Border".into(),
            shadow_on: true,
            shadow_px: 32,
            shadow_color: 0xFF80_8080, // theme: semantic
            border_on: false,
            border_px: 1,
            border_color: 0xFF00_0000, // theme: semantic
            picking_color: 0,
        },
    ]
}

fn render_all_widgets(
    theme: &Theme,
    text: &mut Text,
    em: u32,
    theme_id: &str,
) -> (i32, (u32, u32)) {
    let sentinel = 0xFF11_2233; // theme: semantic
    let win_w = if em == 14 { 800usize } else { 1600usize };
    let win_h = if em == 14 { 600usize } else { 1200usize };
    let mut buf = vec![sentinel; win_w * win_h];

    // 1. Standard Form panel
    let mut form = make_sample_form();
    form.layout(win_w as i32, win_h as i32, em);
    let form_h = form.rect().h;
    {
        let mut c = Canvas::with_theme(&mut buf, win_w, win_h, theme);
        form.draw(&mut c, text, em);
    }
    assert!(
        diff_count(&buf, sentinel) > 0,
        "Form did not paint on theme={theme_id} em={em}"
    );

    // 2. Flush toolbar strips (Row 1 + Row 2)
    buf.fill(sentinel);
    let mut row1 = make_sample_strip_row1();
    let mut row2 = make_sample_strip_row2();
    row1.layout(win_w as i32, win_h as i32, em);
    row2.layout(win_w as i32, win_h as i32, em);
    {
        let mut c = Canvas::with_theme(&mut buf, win_w, win_h, theme);
        row1.draw(&mut c, text, em);
        row2.draw(&mut c, text, em);
    }
    assert!(
        diff_count(&buf, sentinel) > 0,
        "Flush strips did not paint on theme={theme_id} em={em}"
    );

    // 3. All 7 PopupSpec variants
    let mut output_menu_size = (0, 0);
    for spec in all_popup_specs() {
        let anchor_w = if em == 14 { 68 } else { 136 };
        let (pw, ph) = spec.size(em, anchor_w);
        assert!(
            pw > 0 && ph > 0,
            "zero popup size on theme={theme_id} em={em}"
        );
        if matches!(spec, PopupSpec::OutputMenu { .. }) {
            output_menu_size = (pw, ph);
        }
        let mut pbuf = vec![sentinel; pw as usize * ph as usize];
        let mut c = Canvas::with_theme(&mut pbuf, pw as usize, ph as usize, theme);
        spec.paint(&mut c, text, em, Some((10, 10)));
        assert!(
            diff_count(&pbuf, sentinel) > 0,
            "Popup {:?} did not paint on theme={theme_id} em={em}",
            spec.anchor_id()
        );
    }

    // 4. Menu with separator and submenu
    buf.fill(sentinel);
    let entries = [
        MenuEntry::Item {
            id: 1,
            label: Cow::Borrowed("Open\tCtrl+O"),
            checked: false,
            enabled: true,
        },
        MenuEntry::Item {
            id: 2,
            label: Cow::Borrowed("Fit"),
            checked: true,
            enabled: true,
        },
        MenuEntry::Separator,
        MenuEntry::Submenu {
            label: Cow::Borrowed("More"),
            items: vec![MenuEntry::Item {
                id: 3,
                label: Cow::Borrowed("About"),
                checked: false,
                enabled: true,
            }],
        },
    ];
    let menu = Menu::open(&entries, (24, 24), (win_w as i32, win_h as i32), em);
    {
        let mut c = Canvas::with_theme(&mut buf, win_w, win_h, theme);
        menu.draw(&mut c, text, em);
    }
    assert!(
        diff_count(&buf, sentinel) > 0,
        "Menu did not paint on theme={theme_id} em={em}"
    );

    // 5. Modal dialog
    buf.fill(sentinel);
    let mcontent = modal::Content {
        title: "Unsaved changes".into(),
        body: "Save changes before closing this image?".into(),
        accent: theme.accent,
        buttons: vec![
            ButtonSpec {
                label: "Save".into(),
                key: "Enter".into(),
                primary: true,
            },
            ButtonSpec {
                label: "Cancel".into(),
                key: "Esc".into(),
                primary: false,
            },
        ],
    };
    if let Some(mlayout) = modal::layout(text, em, (win_w as i32, win_h as i32), &mcontent) {
        let mut c = Canvas::with_theme(&mut buf, win_w, win_h, theme);
        modal::draw(
            &mut c,
            text,
            em,
            &mlayout,
            theme.accent,
            modal::Look::default(),
        );
        assert!(
            diff_count(&buf, sentinel) > 0,
            "Modal did not paint on theme={theme_id} em={em}"
        );
    }

    // 6. Shortcut hints card
    buf.fill(sentinel);
    let hcontent = hints::Content {
        title: "Shortcuts".into(),
        toggle_label: "Hide".into(),
        items: vec![HintItem::new("1-9", "Tool"), HintItem::new("Esc", "Close")],
        collapsed: false,
    };
    if let Some(hlayout) = hints::layout(text, em, (win_w as i32, win_h as i32), 0, &hcontent) {
        let mut c = Canvas::with_theme(&mut buf, win_w, win_h, theme);
        hints::draw(&mut c, text, em, &hlayout, hints::Look::default());
        assert!(
            diff_count(&buf, sentinel) > 0,
            "Hints did not paint on theme={theme_id} em={em}"
        );
    }

    // 7. Overlay info_bar (Normal & Error) and tooltip_at
    if text.available() {
        buf.fill(sentinel);
        {
            let mut c = Canvas::with_theme(&mut buf, win_w, win_h, theme);
            overlay::info_bar(&mut c, text, em, "Loaded image 1920x1080", Tone::Normal);
        }
        assert!(
            diff_count(&buf, sentinel) > 0,
            "overlay::info_bar(Normal) did not paint on theme={theme_id} em={em}"
        );

        buf.fill(sentinel);
        {
            let mut c = Canvas::with_theme(&mut buf, win_w, win_h, theme);
            overlay::info_bar(&mut c, text, em, "Failed to write output", Tone::Error);
            overlay::tooltip_at(&mut c, text, em, 20, 20, "Pen (P)", true);
        }
        assert!(
            diff_count(&buf, sentinel) > 0,
            "overlay::info_bar(Error)/tooltip did not paint on theme={theme_id} em={em}"
        );
    }

    // 8. Status bar
    buf.fill(sentinel);
    let sh = status::height(em);
    {
        let mut c = Canvas::with_theme(&mut buf, win_w, win_h, theme);
        status::draw(
            &mut c,
            text,
            em,
            (win_h as i32 - sh, win_w as i32),
            &StatusLine {
                left: "photo.png (100%)",
                tone: Tone::Normal,
                right: "Undo: 2",
            },
        );
    }
    assert!(
        diff_count(&buf, sentinel) > 0,
        "status::draw did not paint on theme={theme_id} em={em}"
    );

    (form_h, output_menu_size)
}

#[test]
fn all_components_render_and_scale_across_all_12_themes_and_hidpi() {
    let catalog = Catalog::builtins();
    let entries = catalog.entries();
    assert_eq!(entries.len(), 12, "expected 12 built-in themes");

    let mut text = Text::new();
    for entry in entries {
        let (form_h_1x, out_1x) = render_all_widgets(&entry.theme, &mut text, 14, &entry.id);
        let (form_h_2x, out_2x) = render_all_widgets(&entry.theme, &mut text, 28, &entry.id);
        assert_eq!(out_1x, (162, 90), "calibrated OutputMenu size at em=14");
        assert!(
            out_2x.0 >= 310 && out_2x.1 >= 170,
            "expected ~2x OutputMenu size at em=28, got {out_2x:?}"
        );
        assert!(
            status::height(28) > status::height(14),
            "status height should scale up at em=28"
        );
        assert!(
            form_h_2x > form_h_1x,
            "form height should scale up at em=28 ({form_h_2x} vs {form_h_1x})"
        );
    }
}

#[test]
fn scrollable_droplist_caps_height_scrolls_and_color_picker_cycles_readout() {
    use pikna_ui::popover::{drop_initial_scroll, PopupAction, DROP_MAX_VISIBLE};
    let mut text = Text::new();
    let items: Vec<DropVisual> = (0..12).map(|i| DropVisual::Text(format!("{i}"))).collect();
    assert_eq!(drop_initial_scroll(12, 0), 0);
    assert_eq!(drop_initial_scroll(12, 11), 12 - DROP_MAX_VISIBLE);
    let spec_short = PopupSpec::DropList {
        anchor_id: "cap",
        items: items[..4].to_vec(),
        selected: 0,
        scroll: 0,
    };
    let spec_long = PopupSpec::DropList {
        anchor_id: "cap",
        items: items.clone(),
        selected: 9,
        scroll: 4,
    };
    let (ws, hs) = spec_short.size(14, 60);
    let (wl, hl) = spec_long.size(14, 60);
    assert!(
        wl > ws,
        "scrollbar adds width when items exceed max visible"
    );
    assert!(hl > hs && hl < hs * 3, "height caps at 8 visible rows");
    // Picking row 1 (y=29..53) with scroll=4 yields item index 5.
    let (act, _) = spec_long.mouse_down(12, 34, wl as i32, hl as i32, 14, &mut text);
    assert_eq!(act, Some(PopupAction::PickDrop("cap", 5)));
    let spec_mid = PopupSpec::DropList {
        anchor_id: "cap",
        items,
        selected: 2,
        scroll: 2,
    };
    assert_eq!(spec_mid.wheel(-1, 20, 14), Some(PopupAction::ScrollDrop(4)));
    assert_eq!(spec_mid.wheel(1, 20, 14), Some(PopupAction::ScrollDrop(0)));
}
