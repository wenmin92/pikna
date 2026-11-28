use super::*;

fn line(x: i32, y: i32, w: i32, h: i32) -> Line {
    Line::plain("字", Rect { x, y, w, h })
}

/// 点 `(cx, cy)`（整张图的坐标）归哪几块管。
fn owners(tiles: &[Tile], cx: i64, cy: i64) -> Vec<usize> {
    (0..tiles.len())
        .filter(|&i| tiles[i].own_x.contains(cx) && tiles[i].own_y.contains(cy))
        .collect()
}

#[test]
fn a_picture_within_the_limit_is_a_single_tile() {
    assert_eq!(plan(1920, 1080), vec![Tile::whole(1920, 1080)]);
    assert_eq!(
        plan(MAX_SIDE, MAX_SIDE),
        vec![Tile::whole(MAX_SIDE, MAX_SIDE)]
    );
    // 空图也有一块（识别不出什么，但不能 panic）
    assert_eq!(plan(0, 0).len(), 1);
    assert_eq!(plan(0, 50).len(), 1);
}

#[test]
fn a_long_picture_is_cut_into_overlapping_tiles_none_over_the_limit() {
    for len in [MAX_SIDE + 1, 10_000, 12_000, 20_000, 33_333, 100_000] {
        let tiles = plan(len, 100);
        assert!(tiles.len() >= 2, "{len}");
        assert!(tiles.iter().all(|t| t.w <= MAX_SIDE && t.h == 100), "{len}");
        assert_eq!(tiles[0].x, 0, "{len}");
        let last = tiles.last().unwrap();
        assert_eq!(last.x + last.w, len, "{len}：要盖到末端");
        for pair in tiles.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            assert!(b.x > a.x, "{len}：往前走");
            assert!(
                a.x + a.w >= b.x + OVERLAP,
                "{len}：相邻两块至少重叠 {OVERLAP}"
            );
        }
    }
}

#[test]
fn the_tiles_are_even_rather_than_leaving_a_sliver_at_the_end() {
    let tiles = plan(MAX_SIDE + 1, 10);
    assert_eq!(tiles.len(), 2);
    let widths: Vec<usize> = tiles.iter().map(|t| t.w).collect();
    assert!(widths.iter().all(|&w| w > MAX_SIDE / 2), "{widths:?}");
}

#[test]
fn what_each_tile_owns_covers_the_picture_exactly_once() {
    for len in [MAX_SIDE + 1, 12_000, 47_000] {
        let tiles = plan(len, 1);
        assert_eq!(tiles[0].own_x.start, 0);
        assert_eq!(tiles.last().unwrap().own_x.end, len);
        for pair in tiles.windows(2) {
            assert_eq!(
                pair[0].own_x.end, pair[1].own_x.start,
                "{len}：不留缝、不重叠"
            );
        }
        // 管的范围在块里面
        for t in &tiles {
            assert!(t.own_x.start >= t.x && t.own_x.end <= t.x + t.w, "{len}");
        }
    }
}

#[test]
fn every_line_up_to_the_overlap_height_sits_whole_inside_the_tile_that_owns_it() {
    for len in [MAX_SIDE + 1, 9_000, 12_345, 30_000] {
        let tiles = plan(100, len);
        for top in (0..len as i64 - 1).step_by(41) {
            for height in [6_i64, 60, OVERLAP as i64] {
                if top + height > len as i64 {
                    continue;
                }
                let centre = top + height / 2;
                let who = owners(&tiles, 50, centre);
                assert_eq!(
                    who.len(),
                    1,
                    "高 {len}、行顶 {top}、行高 {height}：只能有一块管它"
                );
                let t = &tiles[who[0]];
                assert!(
                    top >= t.y as i64 && top + height <= (t.y + t.h) as i64,
                    "高 {len}、行顶 {top}、行高 {height}：管它的那块要把整行收进去"
                );
            }
        }
    }
}

#[test]
fn a_big_picture_is_cut_both_ways_and_every_point_has_one_owner() {
    let tiles = plan(15_000, 14_000);
    assert_eq!(tiles.len(), 9);
    // 先一行一行、每行从左到右
    assert_eq!(
        tiles
            .iter()
            .map(|t| (t.x == 0, t.y == 0))
            .collect::<Vec<_>>()[..4],
        [(true, true), (false, true), (false, true), (true, false)]
    );
    for cy in (0..14_000).step_by(373) {
        for cx in (0..15_000).step_by(401) {
            assert_eq!(owners(&tiles, cx, cy).len(), 1, "({cx}, {cy})");
        }
    }
}

#[test]
fn a_line_goes_back_to_whole_picture_coordinates_only_in_the_tile_that_owns_it() {
    // 两块最多盖住 6000 + (6000 - 480) = 11520
    let tiles = plan(100, 11_000);
    assert_eq!(tiles.len(), 2);
    let (first, second) = (&tiles[0], &tiles[1]);
    let cut = first.own_y.end;

    // 第二块里靠上的一行：在重叠区里、中心在分界之前 → 第一块管，第二块不要
    let early = line(5, 10, 80, 30);
    assert!(early.rect.y + second.y as i32 + 15 < cut as i32);
    assert_eq!(second.place(early), None);

    // 第二块里更靠下的一行：放回整张图的坐标
    let late = line(5, 2_000, 80, 30);
    assert_eq!(
        second.place(late),
        Some(line(5, 2_000 + second.y as i32, 80, 30))
    );

    // 第一块里的一行：过了分界就留给第二块
    let beyond = line(5, cut as i32 + 100, 80, 30);
    assert_eq!(first.place(beyond), None);
    assert_eq!(first.place(line(5, 40, 80, 30)), Some(line(5, 40, 80, 30)));
}

#[test]
fn the_words_of_a_line_move_with_it() {
    let tiles = plan(100, 11_000);
    let second = &tiles[1];
    let mut late = line(5, 2_000, 80, 30);
    late.words = vec![
        Word {
            text: "字".to_string(),
            rect: Rect {
                x: 5,
                y: 2_001,
                w: 40,
                h: 28,
            },
        },
        Word {
            text: "字".to_string(),
            rect: Rect {
                x: 45,
                y: 2_001,
                w: 40,
                h: 28,
            },
        },
    ];
    let placed = second.place(late).expect("这一行归第二块");
    let dy = second.y as i32;
    let ys: Vec<i32> = placed.words.iter().map(|w| w.rect.y).collect();
    let xs: Vec<i32> = placed.words.iter().map(|w| w.rect.x).collect();
    assert_eq!(ys, [2_001 + dy, 2_001 + dy]);
    assert_eq!(xs, [5, 45], "横向没有挪");
    assert_eq!(placed.words[0].rect.h, 28);
    // 不归这一块管的行，词也一起丢掉
    let mut early = line(5, 10, 80, 30);
    early.words = vec![Word {
        text: "字".to_string(),
        rect: early.rect,
    }];
    assert_eq!(second.place(early), None);
}

#[test]
fn the_overlap_is_never_more_than_a_third_of_the_limit() {
    // 重叠太大，块就推不动了（步长是 MAX_SIDE - OVERLAP）
    const { assert!(OVERLAP * 3 <= MAX_SIDE) };
    // 引擎对一边的上限是一万：留足余量
    const { assert!(MAX_SIDE <= 8_000) };
}
