use super::*;

/// 一个数据集：0x1C、记录、编号、长度（两字节）、值。
fn set(record: u8, number: u8, value: &[u8]) -> Vec<u8> {
    let mut v = vec![0x1C, record, number];
    v.extend((value.len() as u16).to_be_bytes());
    v.extend(value);
    v
}

fn app(number: u8, value: &str) -> Vec<u8> {
    set(APPLICATION, number, value.as_bytes())
}

fn join(sets: &[Vec<u8>]) -> Vec<u8> {
    sets.concat()
}

fn some(s: &str) -> Option<String> {
    Some(s.to_string())
}

/// 一份典型的、声明了 UTF-8 的 IPTC。
fn typical() -> Vec<u8> {
    join(&[
        set(1, 90, UTF8),
        app(OBJECT_NAME, "外滩"),
        app(HEADLINE, "黄昏"),
        app(CAPTION, "游轮刚刚驶过"),
        app(BYLINE, "张三"),
        app(BYLINE, "李四"),
        app(CREDIT, "Pikna 图库"),
        app(SOURCE, "自己拍的"),
        app(COPYRIGHT, "© 2024 张三"),
        app(KEYWORDS, "上海"),
        app(KEYWORDS, "夜景"),
        app(CITY, "上海"),
        app(SUBLOCATION, "外滩"),
        app(STATE, "上海市"),
        app(COUNTRY, "中国"),
        app(DATE_CREATED, "20240501"),
        app(TIME_CREATED, "123456+0800"),
    ])
}

#[test]
fn a_typical_block_gives_every_field() {
    let d = parse(&typical());
    assert_eq!(d.title, some("外滩"));
    assert_eq!(d.headline, some("黄昏"));
    assert_eq!(d.description, some("游轮刚刚驶过"));
    assert_eq!(d.authors, ["张三", "李四"]);
    assert_eq!(d.credit, some("Pikna 图库"));
    assert_eq!(d.source, some("自己拍的"));
    assert_eq!(d.rights, some("© 2024 张三"));
    assert_eq!(d.keywords, ["上海", "夜景"]);
    assert_eq!(d.city, some("上海"));
    assert_eq!(d.place, some("外滩"));
    assert_eq!(d.state, some("上海市"));
    assert_eq!(d.country, some("中国"));
    assert_eq!(d.taken, some("2024-05-01 12:34:56 +08:00"));
    // IPTC 里没有的字段
    assert_eq!(d.rating, None);
    assert_eq!(d.label, None);
    assert_eq!(d.tool, None);
}

#[test]
fn nothing_to_read_gives_nothing() {
    assert_eq!(parse(&[]), Descriptive::default());
    assert_eq!(parse(b"plain words"), Descriptive::default());
    assert_eq!(parse(&[0; 64]), Descriptive::default());
    // 只有别的记录：不是图片说明
    let other = join(&[
        set(1, 90, UTF8),
        set(7, OBJECT_NAME, b"x"),
        set(8, CAPTION, b"y"),
    ]);
    assert_eq!(parse(&other), Descriptive::default());
}

#[test]
fn text_is_read_as_utf8_when_it_is_valid_and_as_latin1_when_it_is_not() {
    // 没声明字符集，但碰巧是合法的 UTF-8（中文、纯 ASCII）
    let d = parse(&join(&[app(OBJECT_NAME, "没声明"), app(CITY, "Paris")]));
    assert_eq!((d.title, d.city), (some("没声明"), some("Paris")));
    // 没声明，也不是合法的 UTF-8：老软件写的 Latin-1
    let latin1 = join(&[
        set(APPLICATION, CITY, b"Z\xFCrich"),
        set(APPLICATION, STATE, b"Caf\xE9"),
    ]);
    let d = parse(&latin1);
    assert_eq!((d.city, d.state), (some("Zürich"), some("Café")));
    // 声明了 UTF-8 却写坏了：坏字节换成替换字符，别的照读
    let broken = join(&[set(1, 90, UTF8), set(APPLICATION, CITY, b"ok\xFFgo")]);
    assert_eq!(parse(&broken).city, some("ok\u{FFFD}go"));
}

#[test]
fn text_is_tidied_like_every_other_note() {
    let d = parse(&join(&[
        app(OBJECT_NAME, "  \0 标题 \0 \r\n"),
        app(CAPTION, "   "),
    ]));
    assert_eq!(d.title, some("标题"));
    assert_eq!(d.description, None);
}

#[test]
fn only_the_first_of_a_single_value_counts_but_lists_keep_everything() {
    let d = parse(&join(&[
        app(OBJECT_NAME, "先写的"),
        app(OBJECT_NAME, "后写的"),
        app(KEYWORDS, "甲"),
        app(KEYWORDS, ""),
        app(KEYWORDS, "乙"),
    ]));
    assert_eq!(d.title, some("先写的"));
    assert_eq!(d.keywords, ["甲", "乙"]);
}

#[test]
fn lists_are_capped() {
    let many: Vec<Vec<u8>> = (0..1000)
        .map(|i| app(KEYWORDS, &format!("词{i}")))
        .collect();
    let d = parse(&join(&many));
    assert_eq!(d.keywords.len(), MAX_ITEMS);
    assert_eq!(d.keywords[0], "词0");
}

#[test]
fn dates_and_times_are_put_in_one_shape() {
    let taken_of = |date: &str, time: Option<&str>| {
        let mut sets = vec![app(DATE_CREATED, date)];
        sets.extend(time.map(|t| app(TIME_CREATED, t)));
        parse(&join(&sets)).taken
    };
    assert_eq!(taken_of("20240501", None), some("2024-05-01"));
    assert_eq!(
        taken_of("20240501", Some("123456")),
        some("2024-05-01 12:34:56")
    );
    assert_eq!(
        taken_of("20240501", Some("123456+0800")),
        some("2024-05-01 12:34:56 +08:00")
    );
    assert_eq!(
        taken_of("20240501", Some("123456-0530")),
        some("2024-05-01 12:34:56 -05:30")
    );
    // 时区写坏了：时间照用
    assert_eq!(
        taken_of("20240501", Some("123456+8")),
        some("2024-05-01 12:34:56")
    );
    // 时间写坏了：只要日期
    assert_eq!(taken_of("20240501", Some("1234")), some("2024-05-01"));
    assert_eq!(taken_of("20240501", Some("256000")), some("2024-05-01"));
    assert_eq!(taken_of("20240501", Some("ab3456")), some("2024-05-01"));
    // 日期写坏了：什么也没有
    for bad in [
        "",
        "2024",
        "2024050",
        "202405011",
        "2024-05-01",
        "20241301",
        "00000000",
        "abcdefgh",
    ] {
        assert_eq!(taken_of(bad, Some("123456")), None, "{bad:?}");
    }
    // 只有时间没有日期
    assert_eq!(parse(&app(TIME_CREATED, "123456")).taken, None);
}

#[test]
fn an_extended_length_is_understood() {
    // 长度字段最高位为 1：低 15 位说长度占 4 个字节
    let text = "长描述".as_bytes();
    let mut data = vec![
        0x1C,
        APPLICATION,
        CAPTION,
        0x80,
        0x04,
        0,
        0,
        0,
        text.len() as u8,
    ];
    data.extend(text);
    data.extend(app(CITY, "上海"));
    let d = parse(&data);
    assert_eq!(d.description, some("长描述"));
    assert_eq!(d.city, some("上海"));
    // 占几个字节不合理：到此为止
    let nonsense = [
        0x1C,
        APPLICATION,
        CAPTION,
        0x80,
        0x09,
        0,
        0,
        0,
        6,
        1,
        2,
        3,
        4,
        5,
        6,
    ];
    assert_eq!(parse(&nonsense), Descriptive::default());
    let zero = [0x1C, APPLICATION, CAPTION, 0x80, 0x00, 1, 2];
    assert_eq!(parse(&zero), Descriptive::default());
}

#[test]
fn padding_between_and_after_the_datasets_is_skipped() {
    let mut data = vec![0, 0, 0];
    data.extend(app(CITY, "上海"));
    data.extend([0, 0]);
    data.extend(app(STATE, "上海市"));
    data.extend([0; 7]);
    let d = parse(&data);
    assert_eq!((d.city, d.state), (some("上海"), some("上海市")));
}

#[test]
fn a_truncated_block_keeps_what_came_before_the_cut() {
    let data = typical();
    for end in 0..=data.len() {
        let _ = parse(&data[..end]);
    }
    let cut_in_the_value = data.len() - 5;
    let d = parse(&data[..cut_in_the_value]);
    assert_eq!(d.title, some("外滩"));
    // 日期时间是最后写的两条，被截断的那条不当真
    assert_eq!(d.taken, some("2024-05-01"));
    // 长度说得比剩下的多
    let lying = [0x1C, APPLICATION, CAPTION, 0x7F, 0xF0, b'x'];
    assert_eq!(parse(&lying), Descriptive::default());
    // 长度大得放不进 32 位
    let huge = [
        0x1C,
        APPLICATION,
        CAPTION,
        0x80,
        0x04,
        0xFF,
        0xFF,
        0xFF,
        0xFF,
        b'x',
    ];
    assert_eq!(parse(&huge), Descriptive::default());
}

#[test]
fn random_bytes_never_panic() {
    // 简单的伪随机序列，固定种子
    let mut x: u32 = 0x1234_5678;
    for len in [1, 2, 5, 17, 100, 1000, 5000] {
        let bytes: Vec<u8> = (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                // 让 0x1C 多出现一些，才走得进数据集的分支
                if x.is_multiple_of(7) {
                    0x1C
                } else {
                    (x >> 8) as u8
                }
            })
            .collect();
        let _ = parse(&bytes);
        let _ = in_photoshop(&bytes);
    }
}

/// 一个 `8BIM` 资源：编号、名字、数据（按规矩把名字与数据补成偶数字节）。
fn resource(id: u16, name: &str, data: &[u8]) -> Vec<u8> {
    let mut r = b"8BIM".to_vec();
    r.extend(id.to_be_bytes());
    r.push(name.len() as u8);
    r.extend(name.as_bytes());
    if (1 + name.len()) % 2 == 1 {
        r.push(0);
    }
    r.extend((data.len() as u32).to_be_bytes());
    r.extend(data);
    if data.len() % 2 == 1 {
        r.push(0);
    }
    r
}

#[test]
fn the_iptc_block_is_found_among_photoshop_resources() {
    let iptc = typical();
    for name in ["", "a", "ab", "abc"] {
        let resources = [
            resource(0x03ED, name, b"resolution info!"),
            resource(0x0421, name, b"odd"),
            resource(PHOTOSHOP_IPTC, name, &iptc),
            resource(0x0409, "", b"after"),
        ]
        .concat();
        assert_eq!(in_photoshop(&resources), Some(&iptc[..]), "name {name:?}");
    }
    // 数据是奇数个字节：补的那个字节不算在里头
    let odd = app(CITY, "abc");
    assert_eq!(odd.len() % 2, 0);
    let odd = [odd, vec![0x1C]].concat();
    assert_eq!(odd.len() % 2, 1);
    let resources = [
        resource(PHOTOSHOP_IPTC, "", &odd),
        resource(0x0409, "", b"x"),
    ]
    .concat();
    assert_eq!(in_photoshop(&resources), Some(&odd[..]));
}

#[test]
fn photoshop_resources_without_iptc_or_with_a_broken_structure_give_none() {
    assert_eq!(in_photoshop(&[]), None);
    assert_eq!(in_photoshop(b"8BI"), None);
    assert_eq!(in_photoshop(b"not resources at all"), None);
    let no_iptc = [resource(0x03ED, "", b"x"), resource(0x0409, "", b"y")].concat();
    assert_eq!(in_photoshop(&no_iptc), None);
    // 在哪里截断都行
    let whole = [
        resource(0x03ED, "name", b"xyz"),
        resource(PHOTOSHOP_IPTC, "", &typical()),
    ]
    .concat();
    for end in 0..whole.len() {
        let _ = in_photoshop(&whole[..end]);
    }
    // 数据被截掉了不止补齐用的那一个字节
    assert_eq!(in_photoshop(&whole[..whole.len() - 2]), None);
    // 大小说得比剩下的多
    let mut lying = resource(PHOTOSHOP_IPTC, "", b"abcd");
    lying[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(in_photoshop(&lying), None);
    // 第一块之后不是 8BIM：到此为止
    let junk_after = [resource(0x03ED, "", b"x"), b"JUNKJUNKJUNK".to_vec()].concat();
    assert_eq!(in_photoshop(&junk_after), None);
}

#[test]
fn strip_location_erases_only_the_place_fields() {
    let mut data = typical();
    let len = data.len();
    strip_location(&mut data);
    assert_eq!(data.len(), len, "长度不变");
    let d = parse(&data);
    assert_eq!(d.city, None, "城市没了");
    assert_eq!(d.place, None);
    assert_eq!(d.state, None);
    assert_eq!(d.country, None);
    // 别的字段完好
    assert_eq!(d.title, some("外滩"));
    assert_eq!(d.authors, ["张三", "李四"]);
    assert_eq!(d.keywords, ["上海", "夜景"], "关键词不是地点字段，留着");
    assert!(d.taken.is_some());
    // 字节层面：城市值的原文（与标题同一个词）只剩标题那一处
    let count = data
        .windows("上海".len())
        .filter(|w| *w == "上海".as_bytes())
        .count();
    assert_eq!(count, 1, "关键词里的上海还在，城市里的没了");
}

#[test]
fn strip_location_survives_broken_data() {
    strip_location(&mut []);
    strip_location(&mut b"junk".to_vec());
    // 截断的：不 panic，不清到界外
    let mut data = typical();
    data.truncate(data.len() - 3);
    strip_location(&mut data);
}
