use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

#[test]
fn layout_places_buttons_left_to_right_and_close_at_the_right_edge() {
    let l = layout(800, 14);
    let h = bar_height(14);
    assert_eq!(l.bar_h, h);
    assert_eq!(l.cells.len(), BUTTONS.len() + 3);
    assert_eq!(l.cells[0].action, Action::Prev);
    assert_eq!(l.cells[0].x, 0);
    assert_eq!(l.cells[1].x, h);
    // 右端的窗控聚簇照系统标题栏的顺序：最小化、全屏、关闭，关闭贴住右沿
    let n = l.cells.len();
    assert_eq!(l.cells[n - 3].action, Action::Minimize);
    assert_eq!(l.cells[n - 2].action, Action::Fullscreen);
    assert_eq!(l.cells[n - 1].action, Action::Close);
    assert_eq!(l.cells[n - 3].x, 800 - 3 * h);
    let last = l.cells.last().unwrap();
    assert_eq!(last.x + last.w, 800);
    // 互不重叠
    for w in l.cells.windows(2) {
        assert!(w[0].x + w[0].w <= w[1].x);
    }
}

#[test]
fn narrow_windows_drop_buttons_from_the_right_but_keep_close() {
    let h = bar_height(14);
    // 五个按钮宽：行里两个，聚簇三个整整齐齐
    let l = layout(h * 5, 14);
    let names: Vec<Action> = l.cells.iter().map(|c| c.action).collect();
    assert_eq!(
        names,
        vec![
            Action::Prev,
            Action::Next,
            Action::Minimize,
            Action::Fullscreen,
            Action::Close,
        ]
    );
    // 四个按钮宽：行里只剩一个，聚簇还在——窗控比行的尾巴要紧
    let l = layout(h * 4, 14);
    let names: Vec<Action> = l.cells.iter().map(|c| c.action).collect();
    assert_eq!(
        names,
        vec![
            Action::Prev,
            Action::Minimize,
            Action::Fullscreen,
            Action::Close
        ]
    );
    // 三个按钮宽：行里一个都放不下了，聚簇还齐
    let l = layout(h * 3, 14);
    let names: Vec<Action> = l.cells.iter().map(|c| c.action).collect();
    assert_eq!(
        names,
        vec![Action::Minimize, Action::Fullscreen, Action::Close]
    );
    // 再窄：聚簇从左边开始丢——先最小化，再全屏，关闭留到最后
    let names: Vec<Action> = layout(h * 2, 14).cells.iter().map(|c| c.action).collect();
    assert_eq!(names, vec![Action::Fullscreen, Action::Close]);
    let l = layout(h, 14);
    assert_eq!(l.cells.len(), 1);
    assert_eq!(l.cells[0].action, Action::Close);
    // 比一个按钮还窄：什么也放不下
    assert!(layout(h - 1, 14).cells.is_empty());
}

#[test]
fn hit_testing_uses_cells_and_bar_height() {
    let l = layout(800, 14);
    let h = l.bar_h;
    assert_eq!(l.hit(1, 1), Some(Action::Prev));
    assert_eq!(l.hit(h + 1, h - 1), Some(Action::Next));
    assert_eq!(l.hit(799, 0), Some(Action::Close));
    assert_eq!(l.hit(1, h), None, "条的下沿之外");
    assert_eq!(l.hit(1, -1), None);
    // 按钮之间没有空隙；行尾与窗控聚簇之间的空白（拖动把手）不触发任何动作
    let cluster_x = 800 - 3 * h;
    assert_eq!(l.hit(cluster_x - 5, 5), None);
    assert!(l.contains(5) && !l.contains(h));
}

#[test]
fn delete_needs_a_loose_file_and_yields_to_an_open_panel() {
    let none = Look::default();
    assert!(!none.enabled(Action::Delete));
    let file = Look {
        loose_file: true,
        has_file: true,
        ..none
    };
    assert!(file.enabled(Action::Delete));
    // 压缩包里的一页：能“在文件夹中显示”，但不能单独删
    let page = Look {
        loose_file: false,
        has_file: true,
        ..none
    };
    assert!(page.enabled(Action::Reveal) && !page.enabled(Action::Delete));
    // 编辑面板开着：先让位
    let busy = Look {
        tool_open: true,
        ..file
    };
    assert!(!busy.enabled(Action::Delete));
}

#[test]
fn rename_follows_delete_a_loose_file_not_busy_with_a_panel() {
    let none = Look::default();
    assert!(!none.enabled(Action::Rename));
    let file = Look {
        loose_file: true,
        has_file: true,
        ..none
    };
    assert!(file.enabled(Action::Rename));
    // 压缩包里的一页没有自己的文件名可改
    let page = Look {
        loose_file: false,
        has_file: true,
        ..none
    };
    assert!(!page.enabled(Action::Rename));
    // 打不开的文件（没有图）也能改名；面板开着时让位
    assert!(!file.has_picture && file.enabled(Action::Rename));
    let busy = Look {
        tool_open: true,
        ..file
    };
    assert!(!busy.enabled(Action::Rename));
}

#[test]
fn batch_rename_is_there_exactly_when_rename_is() {
    let none = Look::default();
    let file = Look {
        loose_file: true,
        has_file: true,
        ..none
    };
    // 压缩包里的一页：没有自己的文件，也就没有一个文件夹的文件可批量改
    let page = Look {
        loose_file: false,
        has_file: true,
        ..none
    };
    let busy = Look {
        tool_open: true,
        ..file
    };
    for (what, look) in [
        ("没图", none),
        ("文件", file),
        ("页", page),
        ("面板开着", busy),
    ] {
        assert_eq!(
            look.enabled(Action::BatchRename),
            look.enabled(Action::Rename),
            "{what}"
        );
    }
    assert!(file.enabled(Action::BatchRename));
    assert!(!file.has_picture, "打不开的文件也能批量改名");
}

#[test]
fn paste_works_with_nothing_on_show_and_yields_to_an_open_panel() {
    // 没开任何图、没有文件夹，正是最需要“从剪贴板打开”的时候
    let none = Look::default();
    assert!(!none.has_picture && !none.has_file && none.enabled(Action::Paste));
    // 不管眼前是文件、压缩包里的一页，还是上一次贴进来的图
    for look in [
        Look {
            has_picture: true,
            has_file: true,
            loose_file: true,
            ..none
        },
        Look {
            has_picture: true,
            has_file: true,
            ..none
        },
        Look {
            has_picture: true,
            ..none
        },
    ] {
        assert!(look.enabled(Action::Paste));
    }
    // 面板开着：先让位，免得改到一半图被换掉
    let busy = Look {
        tool_open: true,
        has_picture: true,
        ..none
    };
    assert!(!busy.enabled(Action::Paste));
}

#[test]
fn a_slideshow_needs_something_to_turn_to_but_can_always_be_stopped() {
    let none = Look::default();
    assert!(!none.enabled(Action::Slideshow), "只有一张图没什么好放");
    let many = Look {
        can_navigate: true,
        ..none
    };
    assert!(many.enabled(Action::Slideshow) && !many.active(Action::Slideshow));
    // 面板开着、正在改图：不能开始
    let editing = Look {
        tool_open: true,
        ..many
    };
    assert!(!editing.enabled(Action::Slideshow));
    // 播放中：不论怎样都能停
    let playing = Look {
        slideshow_on: true,
        ..editing
    };
    assert!(playing.enabled(Action::Slideshow) && playing.active(Action::Slideshow));
}

#[test]
fn pausing_and_frame_stepping_only_apply_to_a_moving_picture_with_no_panel_open() {
    const ALL: [Action; 3] = [Action::Pause, Action::FramePrev, Action::FrameNext];
    let still = Look {
        has_picture: true,
        ..Look::default()
    };
    for a in ALL {
        assert!(!still.enabled(a), "静态图像没有可停的");
    }
    let moving = Look {
        animated: true,
        ..still
    };
    for a in ALL {
        assert!(moving.enabled(a));
    }
    // 多页文档：能翻页，但它不会自己播放，没有可停的
    let pages = Look {
        paged: true,
        ..moving
    };
    assert!(!pages.enabled(Action::Pause));
    assert!(pages.enabled(Action::FramePrev) && pages.enabled(Action::FrameNext));
    // 面板开着：动画本来就停在当前这一帧，帧号不能再动
    let editing = Look {
        tool_open: true,
        ..moving
    };
    for a in ALL {
        assert!(!editing.enabled(a));
    }
    // 只有“暂停”是开关；停住时它亮着，逐帧不是开关
    let stopped = Look {
        paused: true,
        ..moving
    };
    assert!(stopped.active(Action::Pause) && !moving.active(Action::Pause));
    assert!(!stopped.active(Action::FramePrev) && !stopped.active(Action::FrameNext));
}

#[test]
fn exporting_frames_needs_a_real_animation_and_no_panel() {
    let still = Look {
        has_picture: true,
        ..Look::default()
    };
    assert!(!still.enabled(Action::ExportFrames), "静态图像没有帧");
    // 多页文档与 PDF 的“帧”是页：能翻，但不是动画，导不成一组图
    let pages = Look {
        animated: true,
        paged: true,
        ..still
    };
    assert!(!pages.enabled(Action::ExportFrames));
    let document = Look {
        animated: true,
        ..still
    };
    assert!(!document.enabled(Action::ExportFrames));
    let moving = Look {
        animated: true,
        is_animation: true,
        ..still
    };
    assert!(moving.enabled(Action::ExportFrames));
    // 停住的动画照样能导
    let stopped = Look {
        paused: true,
        ..moving
    };
    assert!(stopped.enabled(Action::ExportFrames));
    let editing = Look {
        tool_open: true,
        ..moving
    };
    assert!(!editing.enabled(Action::ExportFrames), "面板开着时让位");
    assert!(!moving.active(Action::ExportFrames), "它不是开关");
    assert!(!Action::ExportFrames.edits_picture());
}

#[test]
fn the_browsing_order_needs_a_list_and_archives_only_sort_by_name() {
    const ALL: [Action; 8] = [
        Action::SortName,
        Action::SortDate,
        Action::SortSize,
        Action::SortExt,
        Action::SortCreated,
        Action::SortTaken,
        Action::SortRandom,
        Action::SortReverse,
    ];
    for a in ALL {
        assert!(!Look::default().enabled(a), "没有列表就没什么好排");
    }
    // 压缩包里的页：有列表，但不是磁盘上的独立文件，没有修改时间和大小可排
    let archive = Look {
        has_file: true,
        ..Look::default()
    };
    assert!(archive.enabled(Action::SortName) && archive.enabled(Action::SortReverse));
    for a in [
        Action::SortDate,
        Action::SortSize,
        Action::SortExt,
        Action::SortCreated,
        Action::SortTaken,
        Action::SortRandom,
    ] {
        assert!(!archive.enabled(a), "{a:?}");
    }
    let folder = Look {
        loose_file: true,
        ..archive
    };
    for a in ALL {
        assert!(folder.enabled(a));
    }
    // 随机洗出来的牌没有顺序可倒：倒序灰着，也不亮
    let shuffled = Look {
        sort: Order {
            key: SortKey::Random,
            reverse: true,
        },
        ..folder
    };
    assert!(!shuffled.enabled(Action::SortReverse) && !shuffled.active(Action::SortReverse));
    assert!(shuffled.enabled(Action::SortRandom), "再选一次就是重新洗牌");
    // 面板开着：列表正被用着，先别动
    let editing = Look {
        tool_open: true,
        ..folder
    };
    for a in ALL {
        assert!(!editing.enabled(a));
    }
}

#[test]
fn the_sort_items_show_which_order_is_in_force() {
    let plain = Look::default();
    assert!(plain.active(Action::SortName), "默认按名称排");
    assert!(!plain.active(Action::SortDate) && !plain.active(Action::SortSize));
    assert!(!plain.active(Action::SortReverse));
    let newest_first = Look {
        sort: Order {
            key: SortKey::Modified,
            reverse: true,
        },
        ..plain
    };
    assert!(!newest_first.active(Action::SortName) && !newest_first.active(Action::SortSize));
    assert!(newest_first.active(Action::SortDate) && newest_first.active(Action::SortReverse));
    let biggest_first = Look {
        sort: Order {
            key: SortKey::Size,
            reverse: false,
        },
        ..plain
    };
    assert!(biggest_first.active(Action::SortSize) && !biggest_first.active(Action::SortDate));
    for (key, action) in [
        (SortKey::Extension, Action::SortExt),
        (SortKey::Created, Action::SortCreated),
        (SortKey::Taken, Action::SortTaken),
        (SortKey::Random, Action::SortRandom),
    ] {
        let look = Look {
            sort: Order {
                key,
                reverse: false,
            },
            ..plain
        };
        for other in [
            Action::SortName,
            Action::SortDate,
            Action::SortSize,
            Action::SortExt,
            Action::SortCreated,
            Action::SortTaken,
            Action::SortRandom,
        ] {
            assert_eq!(look.active(other), other == action, "{key:?} {other:?}");
        }
    }
}

#[test]
fn copying_needs_a_picture_and_copying_the_file_needs_a_loose_file() {
    let none = Look::default();
    assert!(!none.enabled(Action::Copy) && !none.enabled(Action::CopyFile));
    let picture = Look {
        has_picture: true,
        has_file: true,
        ..none
    };
    assert!(picture.enabled(Action::Copy));
    assert!(
        !picture.enabled(Action::CopyFile),
        "压缩包里的一页没有自己的文件"
    );
    let loose = Look {
        loose_file: true,
        ..picture
    };
    assert!(loose.enabled(Action::CopyFile));
    // 打不开的图（没有画面）仍是个文件，文件还是能复制的
    let broken = Look {
        has_picture: false,
        ..loose
    };
    assert!(!broken.enabled(Action::Copy) && broken.enabled(Action::CopyFile));
    // 面板开着也能复制：复制的是已经在画面上的那张
    let panel = Look {
        tool_open: true,
        ..loose
    };
    assert!(panel.enabled(Action::Copy) && panel.enabled(Action::CopyFile));
}

#[test]
fn cutting_the_file_follows_copying_it_and_properties_need_any_file() {
    let none = Look::default();
    assert!(!none.enabled(Action::CutFile) && !none.enabled(Action::Properties));
    // 压缩包里的一页：没有自己的文件可剪，但压缩包本身有属性可看
    let in_archive = Look {
        has_picture: true,
        has_file: true,
        ..none
    };
    assert!(!in_archive.enabled(Action::CutFile));
    assert!(in_archive.enabled(Action::Properties));
    let loose = Look {
        loose_file: true,
        ..in_archive
    };
    assert!(loose.enabled(Action::CutFile) && loose.enabled(Action::Properties));
    // 打不开的图也是个文件；面板开着也行：剪切不动文件，属性窗口是系统的
    let panel = Look {
        has_picture: false,
        tool_open: true,
        ..loose
    };
    assert!(panel.enabled(Action::CutFile) && panel.enabled(Action::Properties));
}

#[test]
fn a_wallpaper_or_a_print_needs_only_a_picture_on_screen() {
    for action in [Action::Wallpaper, Action::Print] {
        let none = Look::default();
        assert!(!none.enabled(action), "{action:?}");
        // 压缩包里的一页没有自己的文件，画面照样能当壁纸、能打印
        let page = Look {
            has_picture: true,
            has_file: true,
            ..none
        };
        assert!(page.enabled(action), "{action:?}");
        // 面板开着也行：交出去的是已经在画面上的那张
        let panel = Look {
            tool_open: true,
            ..page
        };
        assert!(panel.enabled(action), "{action:?}");
        // 打不开的图没有画面
        let broken = Look {
            has_picture: false,
            ..page
        };
        assert!(!broken.enabled(action), "{action:?}");
    }
}

#[test]
fn the_details_panel_needs_a_picture_and_can_always_be_closed() {
    let none = Look::default();
    assert!(!none.enabled(Action::Exif), "没有图，没有可看的");
    let picture = Look {
        has_picture: true,
        ..none
    };
    assert!(picture.enabled(Action::Exif) && !picture.active(Action::Exif));
    // 改图的面板开着：不让再开（两块面板抢地方）
    let editing = Look {
        tool_open: true,
        ..picture
    };
    assert!(!editing.enabled(Action::Exif));
    // 已经开着的：图没了（打不开的文件）或开了工具面板，也要能关
    let open = Look {
        exif_on: true,
        ..editing
    };
    assert!(open.enabled(Action::Exif) && open.active(Action::Exif));
    let broken = Look {
        has_picture: false,
        exif_on: true,
        ..none
    };
    assert!(broken.enabled(Action::Exif));
}

#[test]
fn the_help_is_there_without_a_picture_and_can_always_be_closed() {
    let none = Look::default();
    assert!(
        none.enabled(Action::Help) && !none.active(Action::Help),
        "欢迎页上也要能看"
    );
    // 改图的面板开着：不让再开（两块面板抢地方）
    let editing = Look {
        tool_open: true,
        ..none
    };
    assert!(!editing.enabled(Action::Help));
    // 已经开着的，随时能关
    let open = Look {
        help_on: true,
        ..editing
    };
    assert!(open.enabled(Action::Help) && open.active(Action::Help));
}

#[test]
fn pinning_the_window_depends_on_the_window_system() {
    let none = Look::default();
    assert!(!none.enabled(Action::OnTop), "窗口系统不让就灰掉");
    let can = Look {
        can_pin: true,
        ..none
    };
    assert!(can.enabled(Action::OnTop) && !can.active(Action::OnTop));
    let pinned = Look {
        on_top_on: true,
        ..can
    };
    assert!(pinned.active(Action::OnTop));
}

#[test]
fn a_path_and_a_reload_need_a_file_on_disk() {
    let none = Look::default();
    assert!(!none.enabled(Action::CopyPath) && !none.enabled(Action::Reload));
    // 压缩包里的一页：有压缩包可重新读，却没有自己的路径可复制
    let page = Look {
        has_picture: true,
        has_file: true,
        ..none
    };
    assert!(page.enabled(Action::Reload) && !page.enabled(Action::CopyPath));
    // 普通文件两样都行
    let loose = Look {
        loose_file: true,
        ..page
    };
    assert!(loose.enabled(Action::Reload) && loose.enabled(Action::CopyPath));
    // 打不开的文件没有画面，照样能重新读（也许是文件刚被修好），路径照样能复制
    let broken = Look {
        has_picture: false,
        ..loose
    };
    assert!(broken.enabled(Action::Reload) && broken.enabled(Action::CopyPath));
    // 面板开着：重新载入会换掉面板正对着的图，让位；路径与画面无关
    let panel = Look {
        tool_open: true,
        ..loose
    };
    assert!(!panel.enabled(Action::Reload) && panel.enabled(Action::CopyPath));
}

#[test]
fn saving_over_needs_a_loose_file_with_something_to_save() {
    let none = Look::default();
    assert!(!none.enabled(Action::SaveOver));
    // 普通文件、有图、有没存的修改：行
    let edited = Look {
        has_picture: true,
        has_file: true,
        loose_file: true,
        unsaved: true,
        ..none
    };
    assert!(edited.enabled(Action::SaveOver));
    // 没有改动：没有可存的
    let clean = Look {
        unsaved: false,
        ..edited
    };
    assert!(!clean.enabled(Action::SaveOver));
    // 压缩包里的页、粘贴来的图：没有可改写的原件
    let page = Look {
        loose_file: false,
        ..edited
    };
    assert!(!page.enabled(Action::SaveOver));
    let pasted = Look {
        has_file: false,
        ..page
    };
    assert!(!pasted.enabled(Action::SaveOver));
    // 面板开着时让位
    let panel = Look {
        tool_open: true,
        ..edited
    };
    assert!(!panel.enabled(Action::SaveOver));
    // 它自己不改图，不受“面板能不能换”的影响
    assert!(!Action::SaveOver.edits_picture());
}

#[test]
fn centring_the_window_needs_a_window_that_can_move() {
    assert!(
        Look::default().enabled(Action::CenterWindow),
        "没有图也能把窗口挪到正中"
    );
    let full = Look {
        fullscreen_on: true,
        ..Look::default()
    };
    assert!(!full.enabled(Action::CenterWindow), "全屏时没有位置可挪");
}

#[test]
fn hot_zone_is_thin_but_never_zero() {
    assert!(hot_zone(14) >= 4 && hot_zone(14) < bar_height(14));
    assert!(hot_zone(1) >= 4);
}

#[test]
fn drawing_marks_hover_and_disabled_states() {
    let mut text = Text::new();
    let mut tb = Toolbar::default();
    let em = 14;
    let l = layout(400, em);
    let (w, h) = (400usize, 60usize);
    let paint = |tb: &mut Toolbar, text: &mut Text, look: Look| {
        let mut buf = vec![0xFF000000u32; w * h];
        tb.draw(&mut Canvas::new(&mut buf, w, h), text, em, &l, &look);
        buf
    };
    let base = Look {
        can_navigate: true,
        has_picture: true,
        ..Look::default()
    };
    let plain = paint(&mut tb, &mut text, base);
    // 条外保持原样，条内被涂
    assert_eq!(plain[(l.bar_h as usize + 2) * w + 5], 0xFF000000);
    assert_ne!(plain[2 * w + 2], 0xFF000000);
    // 悬停的按钮底色更亮
    let hovered = paint(
        &mut tb,
        &mut text,
        Look {
            hover: Some(Action::Next),
            ..base
        },
    );
    let corner = (l.cells[1].x + 1) as usize;
    assert_ne!(plain[w + corner], hovered[w + corner]);
    // 不可用的按钮不响应悬停
    let disabled = Look {
        can_navigate: false,
        hover: Some(Action::Next),
        ..base
    };
    let d = paint(&mut tb, &mut text, disabled);
    let none = paint(
        &mut tb,
        &mut text,
        Look {
            can_navigate: false,
            ..base
        },
    );
    assert_eq!(d[w + corner], none[w + corner]);
}

// ---------- 编辑视图的那一套按钮 ----------

fn edit_layout(width: i32) -> Layout {
    layout_for(Bar::Edit, width, 14)
}

#[test]
fn the_view_bar_is_the_default_and_layout_is_layout_for_the_view_bar() {
    assert_eq!(Bar::default(), Bar::View);
    assert_eq!(layout(900, 14), layout_for(Bar::View, 900, 14));
    assert_eq!(Look::default().bar(), Bar::View);
    let editing = Look {
        edit_view: true,
        ..Look::default()
    };
    assert_eq!(editing.bar(), Bar::Edit);
}

#[test]
fn the_view_bar_has_a_button_that_enters_the_edit_view() {
    let l = layout(4000, 14);
    assert!(l.cells.iter().any(|c| c.action == Action::EditView));
    // 紧挨在“另存为”之后、“信息”之前
    let at = |a| l.cells.iter().position(|c| c.action == a).unwrap();
    assert_eq!(at(Action::EditView), at(Action::Save) + 1);
    assert_eq!(at(Action::Info), at(Action::EditView) + 1);
}

#[test]
fn the_view_bar_has_a_file_list_button_right_after_open() {
    let l = layout(4000, 14);
    let at = |a| l.cells.iter().position(|c| c.action == a).unwrap();
    assert_eq!(at(Action::FileList), at(Action::Open) + 1);
    // 要有别的图可转到；面板开着时让位
    let several = Look {
        can_navigate: true,
        ..Look::default()
    };
    assert!(several.enabled(Action::FileList));
    assert!(!Look::default().enabled(Action::FileList));
    assert!(!Look {
        tool_open: true,
        ..several
    }
    .enabled(Action::FileList));
    assert!(!several.active(Action::FileList), "它不是开关");
}

#[test]
fn the_edit_bar_lists_its_buttons_left_to_right_with_back_at_the_right_edge() {
    let l = edit_layout(1200);
    let names: Vec<Action> = l.cells.iter().map(|c| c.action).collect();
    assert_eq!(
        names,
        vec![
            Action::Undo,
            Action::Redo,
            Action::Compare,
            Action::EditMenu(0),
            Action::Crop,
            Action::Resize,
            Action::Expand,
            Action::Annotate,
            Action::Watermark,
            Action::EditMenu(1),
            Action::EditMenu(2),
            Action::Save,
            Action::EditView,
        ]
    );
    let last = l.cells.last().unwrap();
    assert_eq!(last.x + last.w, 1200, "“返回”贴着右边");
    assert_eq!(l.cells[0].x, 0);
    for pair in l.cells.windows(2) {
        assert!(pair[0].x + pair[0].w <= pair[1].x, "按钮不重叠");
    }
    assert!(l.cells.iter().all(|c| c.w > 0));
    assert_eq!(l.bar_h, bar_height(14), "两套按钮一样高");
}

#[test]
fn a_bar_exactly_as_wide_as_its_bar_width_shows_every_button_and_one_less_pixel_drops_one() {
    for (bar, em) in [(Bar::Edit, 14), (Bar::Edit, 20), (Bar::View, 14)] {
        let need = bar_width(bar, em);
        let (buttons, tail) = bar.buttons();
        let all = layout_for(bar, need, em);
        assert_eq!(
            all.cells.len(),
            buttons.len() + tail.len(),
            "{bar:?} {em}：一个不丢"
        );
        let fewer = layout_for(bar, need - 1, em);
        assert_eq!(
            fewer.cells.len(),
            buttons.len() - 1 + tail.len(),
            "{bar:?} {em}：少一像素，行尾丢一个（聚簇不动）"
        );
    }
    // 字号大了要的宽度也跟着大
    assert!(bar_width(Bar::Edit, 28) > bar_width(Bar::Edit, 14) * 3 / 2);
}

#[test]
fn text_buttons_are_wider_than_icons_and_a_drop_down_is_wider_than_its_label() {
    let l = edit_layout(1200);
    let width = |a: Action| l.cells.iter().find(|c| c.action == a).unwrap().w;
    let icon = bar_height(14);
    assert_eq!(width(Action::Undo), icon);
    assert_eq!(width(Action::Save), icon);
    // 两个汉字的文字按钮：比正方形宽，放得下字
    assert!(width(Action::Crop) > icon);
    assert!(width(Action::Crop) >= label_width("裁剪", 14));
    // 同样两个字的下拉按钮多一个小三角
    assert_eq!(
        width(Action::EditMenu(0)) - width(Action::Crop),
        arrow_room(14)
    );
    // 字号大了，按钮跟着变宽
    let big = layout_for(Bar::Edit, 2400, 28);
    let crop = |l: &Layout| l.cells.iter().find(|c| c.action == Action::Crop).unwrap().w;
    assert!(crop(&big) > crop(&l) * 3 / 2);
}

#[test]
fn label_widths_count_a_cjk_character_as_one_em_and_latin_as_less() {
    assert_eq!(label_width("", 14), 0);
    assert_eq!(label_width("裁剪", 14), 28);
    assert!(label_width("1:1", 14) < label_width("裁剪", 14));
    assert_eq!(label_width("ab", 20), 24);
}

#[test]
fn the_english_labels_are_english_and_make_the_edit_bar_wider() {
    let zh = bar_width(Bar::Edit, 14);
    with_lang(Lang::En, || {
        // 两个汉字换成一个英文单词，按钮要宽些；窗口的最小宽度也跟着变
        assert!(bar_width(Bar::Edit, 14) > zh);
        let mut seen = 0;
        for bar in [Bar::View, Bar::Edit] {
            let (buttons, tail) = bar.buttons();
            for (_, face) in buttons.iter().chain(tail.iter()) {
                if let Face::Label(s) | Face::Menu(s) = face {
                    assert!(!has_cjk(s.tr()), "{}", s.zh());
                    seen += 1;
                }
            }
        }
        assert_eq!(seen, 12, "看图 2 个文字按钮，编辑（含返回）10 个");
        // 按钮排得下：一个不少，互不重叠
        let l = layout_for(Bar::Edit, bar_width(Bar::Edit, 14), 14);
        assert_eq!(l.cells.len(), Bar::Edit.buttons().0.len() + 1);
        for w in l.cells.windows(2) {
            assert!(w[0].x + w[0].w <= w[1].x);
        }
    });
    // 回到中文，宽度也回到原来的
    assert_eq!(bar_width(Bar::Edit, 14), zh);
}

#[test]
fn a_narrow_edit_bar_drops_buttons_from_the_right_but_keeps_back() {
    let wide = edit_layout(1200);
    let back = wide.cells.last().unwrap().w;
    // 只放得下返回与撤销：其余的从右往左丢
    let h = bar_height(14);
    let l = edit_layout(back + h);
    let names: Vec<Action> = l.cells.iter().map(|c| c.action).collect();
    assert_eq!(names, vec![Action::Undo, Action::EditView]);
    // 再窄一点：只剩返回
    let l = edit_layout(back + h - 1);
    assert_eq!(
        l.cells.iter().map(|c| c.action).collect::<Vec<_>>(),
        vec![Action::EditView]
    );
    let l = edit_layout(back);
    assert_eq!(l.cells.len(), 1);
    assert_eq!(l.cells[0].x, 0);
    // 连返回都放不下：什么也没有
    assert!(edit_layout(back - 1).cells.is_empty());
    // 丢的是右边的：每一档留下的都是前面的一段
    let mut kept = 0;
    for width in (back..1200).step_by(7) {
        let n = edit_layout(width).cells.len();
        assert!(n >= kept, "窗口变宽按钮只会多不会少");
        kept = n;
    }
    assert_eq!(kept, wide.cells.len(), "够宽时按钮一个不少");
}

#[test]
fn hit_testing_works_on_the_edit_bar_too() {
    let l = edit_layout(1200);
    let at = |a: Action| l.cells.iter().find(|c| c.action == a).unwrap();
    let crop = at(Action::Crop);
    assert_eq!(l.hit(crop.x + 2, 3), Some(Action::Crop));
    assert_eq!(l.hit(crop.x + crop.w - 1, 3), Some(Action::Crop));
    assert_eq!(l.hit(crop.x + crop.w, 3), Some(Action::Resize));
    assert_eq!(l.hit(1199, 3), Some(Action::EditView));
    assert_eq!(l.hit(crop.x + 2, l.bar_h), None);
    // 返回与最后一个按钮之间的空白不触发任何动作
    let save = at(Action::Save);
    assert_eq!(l.hit(save.x + save.w + 2, 3), None);
}

#[test]
fn the_buttons_of_each_bar_are_not_listed_twice() {
    for bar in [Bar::View, Bar::Edit] {
        let l = layout_for(bar, 4000, 14);
        for (i, a) in l.cells.iter().enumerate() {
            assert!(
                l.cells[..i].iter().all(|b| b.action != a.action),
                "{:?} 在 {bar:?} 里排了两次",
                a.action
            );
        }
    }
}

#[test]
fn the_edit_view_is_entered_with_a_picture_and_no_panel_and_can_always_be_left() {
    let none = Look::default();
    assert!(!none.enabled(Action::EditView), "没有图，没什么可编辑的");
    let picture = Look {
        has_picture: true,
        ..none
    };
    assert!(picture.enabled(Action::EditView) && !picture.active(Action::EditView));
    // A panel that can move into the edit-view dock does not block entering it.
    let dockable = Look {
        tool_open: true,
        tool_dockable: true,
        ..picture
    };
    assert!(dockable.enabled(Action::EditView));
    // Panels unrelated to the picture (settings, conversion, renaming, ...) still block it.
    let busy = Look {
        tool_open: true,
        ..picture
    };
    assert!(!busy.enabled(Action::EditView));
    // 已经在编辑视图里：随时能退出，哪怕图没了或面板开着
    let inside = Look {
        edit_view: true,
        ..busy
    };
    assert!(inside.enabled(Action::EditView) && inside.active(Action::EditView));
    let gone = Look {
        edit_view: true,
        has_picture: false,
        ..none
    };
    assert!(gone.enabled(Action::EditView));
}

#[test]
fn comparing_needs_an_original_and_no_panel() {
    let none = Look::default();
    assert!(!none.enabled(Action::Compare));
    let edited = Look {
        has_picture: true,
        has_original: true,
        ..none
    };
    assert!(edited.enabled(Action::Compare) && !edited.active(Action::Compare));
    // 面板开着时画面是面板的预览：对比让位
    let busy = Look {
        tool_open: true,
        tool_switchable: true,
        ..edited
    };
    assert!(!busy.enabled(Action::Compare));
    // 正在对比的会高亮
    let on = Look {
        compare_on: true,
        ..edited
    };
    assert!(on.active(Action::Compare));
    // 没改过的图没得对比（哪怕有图）
    let fresh = Look {
        has_picture: true,
        ..none
    };
    assert!(!fresh.enabled(Action::Compare));
}

#[test]
fn a_reference_makes_comparing_possible_and_is_set_only_while_no_panel_is_open() {
    let none = Look::default();
    for action in [
        Action::SetReference,
        Action::CompareWith,
        Action::ClearReference,
    ] {
        assert!(!none.enabled(action), "{action:?}：什么都没有时不可用");
    }
    // 没改过的图也能定参照、挑参照；只是还没有参照可取消，也没得对比
    let fresh = Look {
        has_picture: true,
        ..none
    };
    assert!(fresh.enabled(Action::SetReference) && fresh.enabled(Action::CompareWith));
    assert!(!fresh.enabled(Action::ClearReference) && !fresh.enabled(Action::Compare));
    // 定着参照：没改过的图也能和它对比，也能取消；对比开着时高亮
    let referenced = Look {
        has_reference: true,
        ..fresh
    };
    assert!(referenced.enabled(Action::Compare) && !referenced.active(Action::Compare));
    assert!(referenced.enabled(Action::ClearReference));
    let on = Look {
        compare_on: true,
        ..referenced
    };
    assert!(on.active(Action::Compare));
    // 面板开着：对比、定参照、挑参照让位；取消参照只是丢掉一个记着的图，照常能用
    let busy = Look {
        tool_open: true,
        ..referenced
    };
    assert!(!busy.enabled(Action::Compare));
    assert!(!busy.enabled(Action::SetReference) && !busy.enabled(Action::CompareWith));
    assert!(busy.enabled(Action::ClearReference));
    // 眼前没有图（比如打开了空文件夹）：没有可对比的；参照还记着，要取消照样能取消
    let empty = Look {
        has_picture: false,
        ..referenced
    };
    assert!(!empty.enabled(Action::Compare) && empty.enabled(Action::ClearReference));
}

#[test]
fn the_drop_down_buttons_need_a_picture_and_yield_to_a_foreign_panel() {
    let none = Look::default();
    assert!(!none.enabled(Action::EditMenu(0)));
    let picture = Look {
        has_picture: true,
        ..none
    };
    for n in 0..3 {
        assert!(picture.enabled(Action::EditMenu(n)));
    }
    let busy = Look {
        tool_open: true,
        ..picture
    };
    assert!(!busy.enabled(Action::EditMenu(1)));
    // 编辑视图里改图的面板开着：可以换着开别的
    let swapping = Look {
        tool_switchable: true,
        ..busy
    };
    assert!(swapping.enabled(Action::EditMenu(1)));
}

#[test]
fn an_open_edit_panel_yields_to_other_edits_only_when_it_may_be_swapped() {
    let base = Look {
        has_picture: true,
        has_file: true,
        loose_file: true,
        can_undo: true,
        can_redo: true,
        can_navigate: true,
        has_original: true,
        tool_open: true,
        ..Look::default()
    };
    let swappable = Look {
        tool_switchable: true,
        ..base
    };
    for action in Action::all() {
        if action.edits_picture() {
            assert!(!base.enabled(action), "{action:?}：面板开着时该让位");
            assert!(
                swappable.enabled(action),
                "{action:?}：编辑视图里该能换过去"
            );
        } else {
            // 能不能换面板只对改图的动作有影响
            assert_eq!(
                base.enabled(action),
                swappable.enabled(action),
                "{action:?} 不是改图的动作，不该受影响"
            );
        }
    }
}

#[test]
fn exactly_the_editing_actions_are_marked_as_editing() {
    let editing = [
        Action::RotateLeft,
        Action::RotateRight,
        Action::FlipH,
        Action::FlipV,
        Action::RotateAny,
        Action::Perspective,
        Action::Crop,
        Action::Resize,
        Action::Expand,
        Action::Annotate,
        Action::Watermark,
        Action::Adjust,
        Action::Levels,
        Action::Tone,
        Action::Balance,
        Action::Blur,
        Action::Sharpen,
        Action::Mosaic,
        Action::Posterize,
        Action::Denoise,
        Action::SoftFocus,
        Action::Diffuse,
        Action::OilPaint,
        Action::ColorFilter,
        Action::ReplaceColor,
        Action::Grayscale,
        Action::Sepia,
        Action::Invert,
        Action::Emboss,
        Action::Edges,
        Action::Equalize,
        Action::AutoLevels,
        Action::Undo,
        Action::Redo,
    ];
    for action in Action::all() {
        assert_eq!(
            action.edits_picture(),
            editing.contains(&action),
            "{action:?}"
        );
    }
    // 保存、对比、进出编辑视图、下拉菜单本身都不算（它们不改图，或自己决定改什么）
    for action in [
        Action::Save,
        Action::Compare,
        Action::EditView,
        Action::EditMenu(0),
    ] {
        assert!(!action.edits_picture(), "{action:?}");
    }
}

#[test]
fn the_edit_bar_draws_its_icons_labels_and_drop_down_arrows() {
    let mut text = Text::new();
    let mut tb = Toolbar::default();
    let em = 14;
    let (w, h) = (900usize, 60usize);
    let l = layout_for(Bar::Edit, w as i32, em);
    let paint = |tb: &mut Toolbar, text: &mut Text, look: Look| {
        let mut buf = vec![0xFF000000u32; w * h];
        tb.draw(&mut Canvas::new(&mut buf, w, h), text, em, &l, &look);
        buf
    };
    let base = Look {
        edit_view: true,
        has_picture: true,
        can_undo: true,
        ..Look::default()
    };
    let on = paint(&mut tb, &mut text, base);
    // 条内被涂，条外保持原样
    assert_ne!(on[2 * w + 2], 0xFF000000);
    assert_eq!(on[(l.bar_h as usize + 2) * w + 5], 0xFF000000);
    // 撤销可用与不可用，图标的颜色不同
    let off = paint(
        &mut tb,
        &mut text,
        Look {
            can_undo: false,
            ..base
        },
    );
    let undo = l.cells[0];
    let cell_pixels = |buf: &[u32]| -> Vec<u32> {
        (0..l.bar_h as usize)
            .flat_map(|y| {
                (undo.x as usize..(undo.x + undo.w) as usize)
                    .map(move |x| (y, x))
                    .collect::<Vec<_>>()
            })
            .map(|(y, x)| buf[y * w + x])
            .collect()
    };
    assert_ne!(cell_pixels(&on), cell_pixels(&off));
    // 按钮之间的空白处就是条的底色；下拉按钮里（至少有小三角）必须画出了东西，没有字体时也一样
    let save = l.cells.iter().find(|c| c.action == Action::Save).unwrap();
    let bg = on[2 * w + (save.x + save.w + 10) as usize];
    let rotate = l
        .cells
        .iter()
        .find(|c| c.action == Action::EditMenu(0))
        .unwrap();
    let ink = (0..l.bar_h as usize)
        .any(|y| (rotate.x as usize..(rotate.x + rotate.w) as usize).any(|x| on[y * w + x] != bg));
    assert!(ink, "下拉按钮里什么也没画出来");
}

#[test]
fn the_drop_down_arrow_points_down_and_is_symmetric() {
    for em in [10, 14, 20, 28] {
        let (half, gap) = arrow_metrics(em);
        assert!(half >= 2 && gap >= 2, "字号 {em}");
        let (w, h) = (2 * half as usize + 5, half as usize + 5);
        let mut buf = vec![0u32; w * h];
        draw_arrow(&mut Canvas::new(&mut buf, w, h), 2, 2, half, 0xFFFFFFFF);
        let row = |y: usize| (0..w).filter(|&x| buf[y * w + x] != 0).count();
        // 上边最宽，每往下一行两边各收一格，最下面一行只有一个点
        assert_eq!(row(2), 2 * half as usize + 1, "字号 {em}");
        assert_eq!(row(2 + half as usize), 1, "字号 {em}");
        for i in 0..half as usize {
            assert_eq!(row(2 + i) - row(3 + i), 2, "字号 {em}");
        }
        assert_eq!(row(1), 0);
        assert_eq!(row(3 + half as usize), 0);
        // 左右对称
        for y in 2..=2 + half as usize {
            for x in 0..w {
                assert_eq!(buf[y * w + x], buf[y * w + (w - 1 - x)], "字号 {em} 行 {y}");
            }
        }
    }
}

#[test]
fn the_room_a_drop_down_leaves_for_its_arrow_matches_what_is_drawn() {
    for em in [10, 14, 20, 28, 40] {
        let (half, gap) = arrow_metrics(em);
        assert_eq!(arrow_room(em), gap + 2 * half + 1, "字号 {em}");
    }
}

#[test]
fn the_back_button_is_highlighted_while_the_edit_view_is_on() {
    let inside = Look {
        edit_view: true,
        has_picture: true,
        ..Look::default()
    };
    assert!(inside.active(Action::EditView));
    // 看图的那套里，进入编辑视图的按钮同样会亮着
    assert!(Look {
        edit_view: true,
        ..Look::default()
    }
    .active(Action::EditView));
}

#[test]
fn the_gallery_needs_a_folder_to_stand_in_and_no_other_full_screen_thing() {
    let none = Look::default();
    assert!(!none.enabled(Action::Gallery), "什么都没打开，没有图可排");
    let viewing = Look {
        has_picture: true,
        has_file: true,
        loose_file: true,
        can_navigate: true,
        ..none
    };
    assert!(viewing.enabled(Action::Gallery) && !viewing.active(Action::Gallery));
    // 粘贴来的图没有文件夹可排
    let pasted = Look {
        has_file: false,
        loose_file: false,
        ..viewing
    };
    assert!(!pasted.enabled(Action::Gallery));
    // 面板、编辑视图、幻灯片、对比各占一整屏，画廊不叠上去
    for (look, why) in [
        (
            Look {
                tool_open: true,
                ..viewing
            },
            "面板开着",
        ),
        (
            Look {
                edit_view: true,
                ..viewing
            },
            "编辑视图",
        ),
        (
            Look {
                slideshow_on: true,
                ..viewing
            },
            "幻灯片",
        ),
        (
            Look {
                compare_on: true,
                ..viewing
            },
            "对比",
        ),
    ] {
        assert!(!look.enabled(Action::Gallery), "{why}时不该能开画廊");
    }
    // 开着的永远能关，而且菜单上打着勾；哪怕眼前的文件没了
    let open = Look {
        gallery_on: true,
        ..viewing
    };
    assert!(open.enabled(Action::Gallery) && open.active(Action::Gallery));
    let gone = Look {
        gallery_on: true,
        has_file: false,
        has_picture: false,
        ..none
    };
    assert!(gone.enabled(Action::Gallery));
}

#[test]
fn while_the_gallery_is_open_only_what_does_not_touch_the_picture_still_works() {
    let open = Look {
        gallery_on: true,
        has_picture: true,
        has_file: true,
        loose_file: true,
        can_navigate: true,
        can_undo: true,
        can_redo: true,
        unsaved: true,
        has_original: true,
        can_pin: true,
        compare_picks: 3,
        ..Look::default()
    };
    // 灰着的都不在白名单里，白名单里的在这样一份“什么都具备”的处境里都能用
    for action in Action::all() {
        assert_eq!(
            open.enabled(action),
            action.in_gallery(),
            "{action:?}：画廊开着时的可用与否该和白名单一致"
        );
    }
    // 对着画面的几样要紧的：改、存、复制像素都不能碰
    for action in [
        Action::Save,
        Action::SaveOver,
        Action::Copy,
        Action::Crop,
        Action::Next,
        Action::Prev,
        Action::Strip,
    ] {
        assert!(!open.enabled(action), "{action:?}：画廊开着时该灰");
    }
    // 弹出菜单、命令面板、设置、退出与窗口的摆放不在此列；文件类命令对着选中的那一格，也能用
    for action in [
        Action::ShowMenu,
        Action::Palette,
        Action::Settings,
        Action::Escape,
        Action::Close,
        Action::Fullscreen,
        Action::OnTop,
        Action::CenterWindow,
        Action::SortName,
        Action::SortReverse,
        Action::Delete,
        Action::Reveal,
        Action::Properties,
        Action::CopyPath,
        Action::CopyFile,
        Action::CutFile,
        Action::Rename,
        // 画廊里的撤销对的是删除（文件），不是图像的编辑
        Action::Undo,
    ] {
        assert!(open.enabled(action), "{action:?}：画廊开着时该能用");
    }
    // “放大”“缩小”调的是缩略图的大小，不看画面：眼前的图打不开（没有画面）时也能用；
    // 画廊关着就还是看画面的，没有画面时灰着
    let blind = Look {
        has_picture: false,
        ..open
    };
    for action in [Action::ZoomIn, Action::ZoomOut] {
        assert!(
            blind.enabled(action),
            "{action:?}：画廊里没有画面也能调缩略图"
        );
        let shut = Look {
            gallery_on: false,
            ..blind
        };
        assert!(
            !shut.enabled(action),
            "{action:?}：没开画廊时没有画面就灰着"
        );
    }
    // 画廊关着，这个限制就不在
    let shut = Look {
        gallery_on: false,
        ..open
    };
    assert!(shut.enabled(Action::Delete) && shut.enabled(Action::Next));
}

#[test]
fn in_the_gallery_the_file_commands_follow_the_selected_file_not_the_picture() {
    // `has_file` 与 `loose_file` 在画廊里说的是选中的那一格（见 `App::file_target`）
    let file_commands = [
        Action::Delete,
        Action::Reveal,
        Action::Properties,
        Action::CopyPath,
        Action::CopyFile,
        Action::CutFile,
        Action::Rename,
    ];
    let on_disk = Look {
        gallery_on: true,
        has_file: true,
        loose_file: true,
        ..Look::default()
    };
    // 眼前的图打不开（没有画面）也不碍事：对着的是文件，不是像素
    assert!(!on_disk.has_picture);
    for action in file_commands {
        assert!(on_disk.enabled(action), "{action:?}：选中的是磁盘上的文件");
    }
    // 选中的是压缩包里的一格：有压缩包可显示、可看属性，但没有单独的文件可删、可复制
    let in_archive = Look {
        loose_file: false,
        ..on_disk
    };
    for action in [Action::Reveal, Action::Properties] {
        assert!(in_archive.enabled(action), "{action:?}：压缩包本身是文件");
    }
    for action in [
        Action::Delete,
        Action::CopyPath,
        Action::CopyFile,
        Action::CutFile,
        Action::Rename,
    ] {
        assert!(
            !in_archive.enabled(action),
            "{action:?}：压缩包里的一格没有单独的文件"
        );
    }
    // 撤销删除与在看什么无关：压缩包里的一格不挡它，有删除可撤就能用
    let archive_with_undo = Look {
        can_undo: true,
        ..in_archive
    };
    assert!(archive_with_undo.enabled(Action::Undo));
    // 有面板开着（比如设置）时，删除让位：免得顺手一按删了面板正对着的东西
    let busy = Look {
        tool_open: true,
        ..on_disk
    };
    assert!(!busy.enabled(Action::Delete));
    // 画廊里的菜单上，文件类命令是亮的，对着画面的命令是灰的
    for action in file_commands {
        assert!(action.in_gallery(), "{action:?}");
    }
    for action in [Action::Copy, Action::Save, Action::Wallpaper] {
        assert!(!action.in_gallery(), "{action:?}");
    }
}
