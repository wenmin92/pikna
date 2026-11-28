use super::*;

fn view(zoom: f64, ox: f64, oy: f64) -> View {
    View { zoom, ox, oy }
}

fn shot(serial: u64, v: View) -> Shot {
    Shot {
        serial,
        image: (1000.0, 500.0),
        view: v,
        window: (800, 600),
    }
}

fn solid(w: usize, h: usize, argb: u32) -> Bitmap {
    Bitmap::from_argb(w, h, vec![argb; w * h], true)
}

// ---------- 渲哪一块 ----------

#[test]
fn only_an_enlarged_picture_has_anything_to_add() {
    // 缩小着看、正好 100%，打开时的位图已经够清楚：不渲
    for zoom in [0.02, 0.5, 0.999, 1.0, 1.0 + 1e-12] {
        assert!(!enlarged(view(zoom, 0.0, 0.0)), "{zoom}");
    }
    // 超过 100% 就是放大了位图
    for zoom in [1.001, 1.5, 32.0] {
        assert!(enlarged(view(zoom, 0.0, 0.0)), "{zoom}");
    }
}

#[test]
fn the_plan_is_what_is_visible_plus_a_margin_but_never_outside_the_image() {
    // 1000×500 的图放大 2 倍是 2000×1000，窗口 800×600，图左上角在 (-300, -100)
    let region = plan(view(2.0, -300.0, -100.0), (1000.0, 500.0), (800, 600)).unwrap();
    // 露出来的是窗口 (0,0)-(800,600)；每边多 25%（200、150）；上边与图像的边界（-100）取小的
    assert_eq!(
        region,
        Region {
            x: -200,
            y: -100,
            w: 1200,
            h: 850
        }
    );
    // 整张图都在窗口里：就是整张图
    let whole = plan(view(0.5, 100.0, 100.0), (1000.0, 500.0), (800, 600)).unwrap();
    assert_eq!(
        whole,
        Region {
            x: 100,
            y: 100,
            w: 500,
            h: 250
        }
    );
}

#[test]
fn a_fractional_view_gets_a_region_that_still_contains_everything_visible() {
    let v = view(1.37, -12.6, 8.25);
    let region = plan(v, (1000.0, 500.0), (800, 600)).unwrap();
    let seen = seen(v, (1000.0, 500.0), (800, 600)).unwrap();
    assert!(region.contains(seen.outward()), "{region:?} {seen:?}");
    // 图像的边在 -12.6：整数的块从 -13 起，才盖得住那一列半透明的边缘像素
    assert_eq!(region.x, -13);
}

#[test]
fn nothing_is_planned_when_the_image_is_out_of_the_window() {
    for v in [
        view(1.0, 900.0, 0.0),
        view(1.0, -1000.0, 0.0),
        view(1.0, 0.0, 700.0),
        view(1.0, 0.0, -500.0),
        // 只是边挨着窗口也不算露出来
        view(1.0, 800.0, 0.0),
    ] {
        assert_eq!(plan(v, (1000.0, 500.0), (800, 600)), None, "{v:?}");
    }
}

#[test]
fn a_window_too_big_for_a_margin_gets_less_of_it_and_a_hopeless_one_gets_none() {
    let huge = (1.0e5, 1.0e5);
    // 4000×4000 正好装得下，但装不下边：只渲露出来的
    let region = plan(view(1.0, 0.0, 0.0), huge, (4000, 4000)).unwrap();
    assert_eq!((region.w, region.h), (4000, 4000));
    // 4096×4096 是 1677 万像素的上限，也装得下
    assert!(plan(view(1.0, 0.0, 0.0), huge, (4096, 4096)).is_some());
    // 再大就渲不了了
    assert_eq!(plan(view(1.0, 0.0, 0.0), huge, (4200, 4000)), None);
    // 稍小一点的窗口，留得下一圈窄一些的边
    let narrow = plan(view(1.0, 0.0, 0.0), huge, (3500, 3500)).unwrap();
    assert!(narrow.w > 3500 && narrow.w < 3500 + 2 * 875, "{narrow:?}");
    assert!(narrow.fits());
}

#[test]
fn a_tile_description_puts_the_image_corner_where_it_really_is_inside_the_region() {
    let v = view(2.5, -300.0, -100.25);
    let region = Region {
        x: -200,
        y: -100,
        w: 640,
        h: 480,
    };
    let tile = region.tile(v);
    assert_eq!(tile.zoom, 2.5);
    // 图像的左上角在窗口的 (-300, -100.25)，块的左上角在窗口的 (-200, -100)
    assert_eq!((tile.ox, tile.oy), (-100.0, -0.25));
    assert_eq!((tile.w, tile.h), (640, 480));
    assert!(Tile::fits(u64::from(tile.w), u64::from(tile.h)));
}

// ---------- 渲好的一块还能不能用 ----------

fn shown_at(v: View) -> Shown {
    let region = plan(v, (1000.0, 500.0), (800, 600)).unwrap();
    Shown {
        serial: 1,
        region,
        view: v,
        bmp: solid(region.w as usize, region.h as usize, 0xFF445566),
    }
}

#[test]
fn a_shown_tile_follows_the_picture_only_when_it_moved_by_whole_pixels() {
    let at = view(2.0, -300.0, -100.0);
    let shown = shown_at(at);
    let home = (shown.region.x, shown.region.y);
    assert_eq!(shown.place(at), Some(home));
    // 拖动图像：位置差整数个像素，块跟着挪
    assert_eq!(
        shown.place(view(2.0, -290.0, -130.0)),
        Some((home.0 + 10, home.1 - 30))
    );
    // 差半个像素，对不上放大的位图里的像素了
    assert_eq!(shown.place(view(2.0, -299.5, -100.0)), None);
    assert_eq!(shown.place(view(2.0, -300.0, -99.9)), None);
    // 倍数不一样
    assert_eq!(shown.place(view(2.01, -300.0, -100.0)), None);
    // 算出来的倍数有一丁点误差不算不一样
    assert_eq!(
        shown.place(view(2.0 * (1.0 + 1e-12), -300.0, -100.0)),
        Some(home)
    );
}

#[test]
fn a_shown_tile_covers_the_view_until_the_picture_is_dragged_past_its_margin() {
    let at = view(2.0, -300.0, -100.0);
    let shown = shown_at(at);
    let image = (1000.0, 500.0);
    let window = (800, 600);
    assert!(shown.covers(at, image, window));
    // 边是窗口边长的 25%（200）：往右拖 150 个像素，左边多露出来的还在块里
    assert!(shown.covers(view(2.0, -150.0, -100.0), image, window));
    // 拖得超过了边，露出来的一部分不在块里了
    assert!(!shown.covers(view(2.0, -50.0, -100.0), image, window));
    // 倍数变了、位置错了半个像素，都不算盖住
    assert!(!shown.covers(view(2.5, -300.0, -100.0), image, window));
    assert!(!shown.covers(view(2.0, -299.5, -100.0), image, window));
    // 整张图都拖到窗口外去了：没什么要盖的
    assert!(shown.covers(view(2.0, 900.0, 0.0), image, window));
}

#[test]
fn only_the_tile_of_this_picture_is_painted_and_where_it_belongs() {
    let at = view(1.0, 1.0, 1.0);
    let tiles = Tiles {
        shown: Some(Shown {
            serial: 7,
            region: Region {
                x: 1,
                y: 1,
                w: 2,
                h: 2,
            },
            view: at,
            bmp: solid(2, 2, 0xFF123456),
        }),
        ..Tiles::default()
    };
    let mut buf = vec![0u32; 5 * 4];
    // 别的图的编号：不画
    tiles.paint(&mut buf, 5, 4, at, 8);
    assert!(buf.iter().all(|&p| p == 0));
    // 这张图，视图没动：画在块的位置
    tiles.paint(&mut buf, 5, 4, at, 7);
    let lit: Vec<usize> = (0..buf.len()).filter(|&i| buf[i] != 0).collect();
    assert_eq!(lit, [6, 7, 11, 12]);
    // 视图往右拖了 2 个像素：块跟着挪
    let mut buf = vec![0u32; 5 * 4];
    tiles.paint(&mut buf, 5, 4, view(1.0, 3.0, 1.0), 7);
    let lit: Vec<usize> = (0..buf.len()).filter(|&i| buf[i] != 0).collect();
    assert_eq!(lit, [8, 9, 13, 14]);
    // 倍数变了：不画（画了就和放大的位图对不上）
    let mut buf = vec![0u32; 5 * 4];
    tiles.paint(&mut buf, 5, 4, view(2.0, 1.0, 1.0), 7);
    assert!(buf.iter().all(|&p| p == 0));
}

// ---------- 什么时候渲 ----------

fn after(now: Instant, ms: u64) -> Instant {
    now + Duration::from_millis(ms)
}

#[test]
fn a_new_picture_is_rendered_at_once_but_a_moving_view_waits_for_it_to_stop() {
    let now = Instant::now();
    let mut tiles = Tiles::default();
    let first = shot(1, view(1.0, 0.0, 0.0));
    tiles.observe(now, Some(first));
    assert_eq!(tiles.due, Some(now), "刚打开的图，先显示位图，马上就去渲");
    // 视图动了：重新计时，等它停下来
    let moved = shot(1, view(1.3, -20.0, -10.0));
    tiles.observe(after(now, 50), Some(moved));
    assert_eq!(tiles.due, Some(after(now, 50) + SETTLE));
    // 又动：计时往后推
    let again = shot(1, view(1.6, -40.0, -20.0));
    tiles.observe(after(now, 100), Some(again));
    assert_eq!(tiles.due, Some(after(now, 100) + SETTLE));
    // 重画了一次但视图没变（比如提示条到期）：不该把计时往后推
    tiles.observe(after(now, 150), Some(again));
    assert_eq!(tiles.due, Some(after(now, 100) + SETTLE));
}

#[test]
fn a_result_is_used_once_and_only_if_it_answers_the_latest_request() {
    let now = Instant::now();
    let mut tiles = Tiles::default();
    let s = shot(3, view(2.0, -300.0, -100.0));
    tiles.observe(now, Some(s));
    let (ticket, region) = tiles.request(s).expect("要渲");
    assert_eq!(tiles.due, None);
    assert_eq!(tiles.latest.load(Ordering::Acquire), ticket);
    let bmp = || solid(region.w as usize, region.h as usize, 0xFF778899);
    // 编号对不上的（别的请求的）不要，在路上的那次请求还留着
    assert!(!tiles.accept(ticket + 1, Some(3), Ok(bmp())));
    assert!(tiles.pending.is_some());
    // 编号对得上，但眼前已经不是发请求时的那张图了（翻页了）：不要
    assert!(!tiles.accept(ticket, Some(4), Ok(bmp())));
    assert!(tiles.shown.is_none());
    // 重新来一次：对得上就采用，同一个结果再来一遍不再采用
    tiles.observe(now, Some(shot(3, view(2.0, -310.0, -100.0))));
    let (ticket2, region2) = tiles.request(shot(3, view(2.0, -310.0, -100.0))).unwrap();
    assert!(ticket2 > ticket);
    assert!(
        !tiles.accept(ticket, Some(3), Ok(bmp())),
        "旧请求早就作废了"
    );
    let fresh = || solid(region2.w as usize, region2.h as usize, 0xFF778899);
    assert!(tiles.accept(ticket2, Some(3), Ok(fresh())));
    assert!(!tiles.accept(ticket2, Some(3), Ok(fresh())));
    assert!(tiles.shown.is_some());
}

#[test]
fn a_view_change_calls_off_the_request_on_its_way() {
    let now = Instant::now();
    let mut tiles = Tiles::default();
    let s = shot(1, view(2.0, -300.0, -100.0));
    tiles.observe(now, Some(s));
    let (ticket, _) = tiles.request(s).unwrap();
    assert_eq!(tiles.latest.load(Ordering::Acquire), ticket);
    // 视图动了：后台的活儿看到的“最新编号”变了，就该收手
    tiles.observe(after(now, 10), Some(shot(1, view(2.2, -310.0, -100.0))));
    assert_ne!(tiles.latest.load(Ordering::Acquire), ticket);
    assert!(tiles.pending.is_none());
}

#[test]
fn an_accepted_tile_is_kept_and_a_redraw_because_of_it_does_not_ask_for_another() {
    let now = Instant::now();
    let mut tiles = Tiles::default();
    let s = shot(5, view(2.0, -300.0, -100.0));
    tiles.observe(now, Some(s));
    let (ticket, region) = tiles.request(s).unwrap();
    let ok = tiles.accept(
        ticket,
        Some(5),
        Ok(solid(region.w as usize, region.h as usize, 0xFF010203)),
    );
    assert!(ok);
    assert!(tiles.shown.is_some());
    // 因为它来了而重画：视图没变，不再要渲
    tiles.observe(after(now, 300), Some(s));
    assert_eq!(tiles.due, None);
    assert!(tiles.pending.is_none());
    // 拖动一点，还在边里：不用重渲
    tiles.observe(after(now, 400), Some(shot(5, view(2.0, -250.0, -80.0))));
    assert_eq!(tiles.due, None, "拖动整数个像素、没出边，原来那块还管用");
    // 拖过了边：要重渲
    tiles.observe(after(now, 500), Some(shot(5, view(2.0, 100.0, -80.0))));
    assert_eq!(tiles.due, Some(after(now, 500) + SETTLE));
    // 到点了才发现还盖得住的（比如拖回来了）也不发活
    tiles.observe(after(now, 600), Some(s));
    assert_eq!(tiles.request(s).map(|(t, _)| t), None);
}

#[test]
fn a_failed_or_misshapen_result_leaves_the_picture_as_it_was() {
    let now = Instant::now();
    let mut tiles = Tiles::default();
    let s = shot(5, view(2.0, -300.0, -100.0));
    tiles.observe(now, Some(s));
    let (ticket, _) = tiles.request(s).unwrap();
    assert!(!tiles.accept(ticket, Some(5), Err("渲染进程没了".into())));
    assert!(tiles.shown.is_none());
    // 尺寸不是要的那一块
    let (ticket, region2) = {
        tiles.observe(after(now, 200), Some(shot(5, view(2.0, -301.0, -100.0))));
        tiles.request(shot(5, view(2.0, -301.0, -100.0))).unwrap()
    };
    assert!(!tiles.accept(
        ticket,
        Some(5),
        Ok(solid(
            region2.w as usize + 1,
            region2.h as usize,
            0xFF000000
        ))
    ));
    assert!(tiles.shown.is_none());
}

#[test]
fn another_picture_drops_the_old_tile_and_no_picture_clears_everything() {
    let now = Instant::now();
    let mut tiles = Tiles::default();
    let s = shot(1, view(2.0, -300.0, -100.0));
    tiles.observe(now, Some(s));
    let (ticket, region) = tiles.request(s).unwrap();
    assert!(tiles.accept(
        ticket,
        Some(1),
        Ok(solid(region.w as usize, region.h as usize, 0xFF0A0B0C))
    ));
    // 换了一张图：旧图的块不能留着盖在新图上，新图马上就渲
    tiles.observe(after(now, 10), Some(shot(2, view(2.0, -300.0, -100.0))));
    assert!(tiles.shown.is_none());
    assert_eq!(tiles.due, Some(after(now, 10)));
    // 眼前没有矢量图了（翻到了照片）：全清掉
    tiles.observe(after(now, 20), None);
    assert!(tiles.shown.is_none() && tiles.seen.is_none() && tiles.due.is_none());
    // 一直没有矢量图时，重画再多次也不碰状态
    let ticket_before = tiles.ticket;
    tiles.observe(after(now, 30), None);
    assert_eq!(tiles.ticket, ticket_before);
}

#[test]
fn nothing_is_requested_when_nothing_is_visible() {
    let now = Instant::now();
    let mut tiles = Tiles::default();
    let off = shot(1, view(1.0, 5000.0, 0.0));
    tiles.observe(now, Some(off));
    assert!(tiles.due.is_some());
    assert_eq!(tiles.request(off).map(|(t, _)| t), None);
    assert_eq!(tiles.due, None);
    assert!(tiles.pending.is_none());
}
