use super::*;

/// 一份典型的 Lightroom 导出的 XMP（精简过）：属性简写、多语言（Alt）、有序（Seq）、无序（Bag）都有，
/// 还有我们不看的编辑历史。
const PACKET: &str = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Adobe XMP Core 7.0-c000">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/"
    xmlns:Iptc4xmpCore="http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/"
    xmlns:xmpMM="http://ns.adobe.com/xap/1.0/mm/"
    xmp:Rating="4"
    xmp:Label="Red"
    xmp:CreatorTool="Adobe Photoshop Lightroom Classic 13.0 (Windows)"
    xmp:CreateDate="2024-05-01T12:34:56.78+08:00"
    photoshop:Country="China"
    photoshop:State="Shanghai"
    photoshop:City="Shanghai"
    photoshop:Credit="Pikna 图库"
    photoshop:Source="自己拍的"
    photoshop:Headline="外滩的黄昏"
    Iptc4xmpCore:Location="The Bund">
   <dc:title>
    <rdf:Alt>
     <rdf:li xml:lang="x-default">黄昏的外滩</rdf:li>
    </rdf:Alt>
   </dc:title>
   <dc:description>
    <rdf:Alt>
     <rdf:li xml:lang="en-US">Dusk at the Bund</rdf:li>
     <rdf:li xml:lang="x-default">黄昏时分的外滩，游轮刚刚驶过</rdf:li>
    </rdf:Alt>
   </dc:description>
   <dc:creator>
    <rdf:Seq>
     <rdf:li>张三</rdf:li>
     <rdf:li>李四</rdf:li>
    </rdf:Seq>
   </dc:creator>
   <dc:rights>
    <rdf:Alt>
     <rdf:li xml:lang="x-default">© 2024 张三</rdf:li>
    </rdf:Alt>
   </dc:rights>
   <dc:subject>
    <rdf:Bag>
     <rdf:li>上海</rdf:li>
     <rdf:li>外滩</rdf:li>
     <rdf:li>夜景</rdf:li>
    </rdf:Bag>
   </dc:subject>
   <xmpMM:History>
    <rdf:Seq>
     <rdf:li rdf:parseType="Resource">
      <stEvt:action>saved</stEvt:action>
      <stEvt:softwareAgent>Adobe Photoshop</stEvt:softwareAgent>
     </rdf:li>
    </rdf:Seq>
   </xmpMM:History>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#;

fn read(xml: &str) -> Descriptive {
    parse(xml.as_bytes())
}

/// 把 `body` 包进最常见的外壳：声明常用的几个命名空间，放进一个 `rdf:Description`。
fn wrapped(body: &str) -> String {
    format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:xmp="http://ns.adobe.com/xap/1.0/"
 xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/" xmlns:exif="http://ns.adobe.com/exif/1.0/">{body}</rdf:Description>
</rdf:RDF></x:xmpmeta>"#
    )
}

fn some(s: &str) -> Option<String> {
    Some(s.to_string())
}

#[test]
fn a_typical_packet_gives_every_field() {
    let d = read(PACKET);
    assert_eq!(d.title, some("黄昏的外滩"));
    assert_eq!(d.headline, some("外滩的黄昏"));
    assert_eq!(d.description, some("黄昏时分的外滩，游轮刚刚驶过"));
    assert_eq!(d.authors, ["张三", "李四"]);
    assert_eq!(d.rights, some("© 2024 张三"));
    assert_eq!(d.keywords, ["上海", "外滩", "夜景"]);
    assert_eq!(d.rating, Some(4));
    assert_eq!(d.label, some("Red"));
    assert_eq!(
        d.tool,
        some("Adobe Photoshop Lightroom Classic 13.0 (Windows)")
    );
    assert_eq!(d.taken, some("2024-05-01 12:34:56 +08:00"));
    assert_eq!(d.country, some("China"));
    assert_eq!(d.state, some("Shanghai"));
    assert_eq!(d.city, some("Shanghai"));
    assert_eq!(d.place, some("The Bund"));
    assert_eq!(d.credit, some("Pikna 图库"));
    assert_eq!(d.source, some("自己拍的"));
}

#[test]
fn nothing_to_read_gives_nothing() {
    assert_eq!(parse(b""), Descriptive::default());
    assert_eq!(parse(b"just words"), Descriptive::default());
    assert_eq!(parse(&[0xFF, 0xFE, 0x00, 0x3C]), Descriptive::default());
    assert_eq!(
        read(&wrapped("<xmpMM:History/><foo:bar>1</foo:bar>")),
        Descriptive::default()
    );
}

#[test]
fn a_language_alternative_prefers_the_default_and_falls_back_to_the_first() {
    let d = read(&wrapped(
        r#"<dc:title><rdf:Alt><rdf:li xml:lang="de">Abend</rdf:li><rdf:li xml:lang="x-default">晚上</rdf:li></rdf:Alt></dc:title>
<dc:description><rdf:Alt><rdf:li xml:lang="de">Hallo</rdf:li><rdf:li xml:lang="fr">Salut</rdf:li></rdf:Alt></dc:description>"#,
    ));
    assert_eq!(d.title, some("晚上"));
    assert_eq!(d.description, some("Hallo"));
}

#[test]
fn plain_element_values_work_like_attributes() {
    let d = read(&wrapped(
        "<xmp:Rating>3</xmp:Rating><dc:title>直接写的标题</dc:title><xmp:Label/><photoshop:City> 北京 </photoshop:City>",
    ));
    assert_eq!(d.rating, Some(3));
    assert_eq!(d.title, some("直接写的标题"));
    assert_eq!(d.label, None);
    assert_eq!(d.city, some("北京"));
}

#[test]
fn prefixes_are_resolved_by_the_address_they_are_bound_to() {
    let xml = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description xmlns:d="http://purl.org/dc/elements/1.1/" xmlns:p="http://ns.adobe.com/photoshop/1.0/" p:City="成都">
<d:title>别名前缀</d:title></rdf:Description></rdf:RDF>"#;
    let d = read(xml);
    assert_eq!(d.title, some("别名前缀"));
    assert_eq!(d.city, some("成都"));
}

#[test]
fn a_fragment_without_declarations_still_understands_the_usual_prefixes() {
    let d = read(
        "<rdf:RDF><rdf:Description xmp:Rating=\"2\"><dc:title>残片</dc:title></rdf:Description></rdf:RDF>",
    );
    assert_eq!(d.rating, Some(2));
    assert_eq!(d.title, some("残片"));
}

#[test]
fn entities_and_cdata_are_unescaped() {
    let d = read(&wrapped(
        r#"<dc:title>Tom &amp; Jerry &lt;1&gt; &quot;a&quot; &apos;b&apos; &#20013;&#x6587;</dc:title>
<dc:rights><![CDATA[a < b && c]]></dc:rights>"#,
    ));
    assert_eq!(d.title, some("Tom & Jerry <1> \"a\" 'b' 中文"));
    assert_eq!(d.rights, some("a < b && c"));
    // 属性值里也一样；不认识的实体与编号不对的字符引用原样留着
    let d = read(&wrapped(
        r#"<photoshop:City>a &unknown; b &#xD800; c &amp</photoshop:City>"#,
    ));
    assert_eq!(d.city, some("a &unknown; b &#xD800; c &amp"));
    let xml = r#"<rdf:RDF><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Label="R&amp;D &gt; 3"/></rdf:RDF>"#;
    assert_eq!(read(xml).label, some("R&D > 3"));
}

#[test]
fn comments_and_processing_instructions_are_skipped() {
    let d = read(&wrapped(
        "<!-- <dc:title>注释里的</dc:title> --><?pi <dc:title>指令里的</dc:title> ?><dc:title>真的</dc:title>",
    ));
    assert_eq!(d.title, some("真的"));
}

#[test]
fn a_greater_than_sign_inside_an_attribute_does_not_end_the_tag() {
    let d = read(&wrapped(
        r#"<photoshop:City note="a>b" hint='c>d'>上海</photoshop:City>"#,
    ));
    assert_eq!(d.city, some("上海"));
}

#[test]
fn ratings_outside_the_scale_are_ignored() {
    let rating_of = |v: &str| read(&wrapped(&format!("<xmp:Rating>{v}</xmp:Rating>"))).rating;
    assert_eq!(rating_of("-1"), Some(-1));
    assert_eq!(rating_of("0"), None);
    assert_eq!(rating_of("5"), Some(5));
    assert_eq!(rating_of("6"), None);
    assert_eq!(rating_of("4.4"), Some(4));
    assert_eq!(rating_of("lots"), None);
    assert_eq!(rating_of(""), None);
}

#[test]
fn the_best_source_decides_the_time_it_was_taken() {
    let taken = |body: &str| read(&wrapped(body)).taken;
    let create = "<xmp:CreateDate>2020-01-01T00:00:00</xmp:CreateDate>";
    let created = "<photoshop:DateCreated>2021-02-02T01:02:03Z</photoshop:DateCreated>";
    let original = "<exif:DateTimeOriginal>2022-03-03T10:11:12</exif:DateTimeOriginal>";
    assert_eq!(taken(create), some("2020-01-01 00:00:00"));
    assert_eq!(
        taken(&format!("{create}{created}")),
        some("2021-02-02 01:02:03 UTC")
    );
    // 与它们在文件里的先后无关
    assert_eq!(
        taken(&format!("{original}{created}{create}")),
        some("2022-03-03 10:11:12")
    );
    assert_eq!(
        taken(&format!("{create}{created}{original}")),
        some("2022-03-03 10:11:12")
    );
    // 优先级高的写坏了，就用下一个
    let broken = "<exif:DateTimeOriginal>yesterday</exif:DateTimeOriginal>";
    assert_eq!(
        taken(&format!("{broken}{create}")),
        some("2020-01-01 00:00:00")
    );
}

#[test]
fn dates_are_put_in_one_shape() {
    assert_eq!(date("2024-05-01").as_deref(), Some("2024-05-01"));
    assert_eq!(
        date("2024-05-01T08:09").as_deref(),
        Some("2024-05-01 08:09:00")
    );
    assert_eq!(
        date("2024-05-01T08:09:10").as_deref(),
        Some("2024-05-01 08:09:10")
    );
    assert_eq!(
        date("2024-05-01T08:09:10.123456").as_deref(),
        Some("2024-05-01 08:09:10")
    );
    assert_eq!(
        date("2024-05-01T08:09:10Z").as_deref(),
        Some("2024-05-01 08:09:10 UTC")
    );
    assert_eq!(
        date("2024-05-01T08:09:10-05:30").as_deref(),
        Some("2024-05-01 08:09:10 -05:30")
    );
    assert_eq!(
        date("  2024-05-01 08:09:10  ").as_deref(),
        Some("2024-05-01 08:09:10")
    );
    for bad in [
        "",
        "2024",
        "2024-05",
        "2024-13-01",
        "0000-00-00",
        "2024-05-01T25:00:00",
        "2024-05-01T08:61:00",
        "2024-05-01T08",
        "2024-05-01T08:09:10+0800",
        "2024-05-01T08:09:10 PM",
        "20240501",
        "2024-5-1",
    ] {
        assert_eq!(date(bad), None, "{bad:?}");
    }
}

#[test]
fn structured_values_do_not_leak_into_the_fields() {
    let d = read(&wrapped(
        r#"<dc:subject><rdf:Bag>
 <rdf:li rdf:parseType="Resource"><x:nested>藏在里面的</x:nested></rdf:li>
 <rdf:li>外面的</rdf:li>
</rdf:Bag></dc:subject>
<dc:creator><rdf:Seq><rdf:li><rdf:Description><photoshop:City>别处</photoshop:City></rdf:Description></rdf:li></rdf:Seq></dc:creator>
<dc:title><rdf:Alt><rdf:li xml:lang="x-default"><b>粗</b>体</rdf:li></rdf:Alt></dc:title>"#,
    ));
    assert_eq!(d.keywords, ["外面的"]);
    assert!(d.authors.is_empty());
    assert_eq!(d.city, None);
    // 直接写在 li 里的文字留下，嵌套元素里的不算
    assert_eq!(d.title, some("体"));
}

#[test]
fn blank_list_items_are_dropped() {
    let d = read(&wrapped(
        "<dc:subject><rdf:Bag><rdf:li>甲</rdf:li><rdf:li>  </rdf:li><rdf:li/><rdf:li>乙</rdf:li></rdf:Bag></dc:subject>",
    ));
    assert_eq!(d.keywords, ["甲", "乙"]);
}

#[test]
fn several_description_blocks_add_up_and_the_first_value_wins() {
    let xml = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
 xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:xmp="http://ns.adobe.com/xap/1.0/">
<rdf:Description xmp:Label="第一个"><dc:title>先出现</dc:title></rdf:Description>
<rdf:Description xmp:Label="第二个" xmp:Rating="2"><dc:title>后出现</dc:title></rdf:Description>
</rdf:RDF>"#;
    let d = read(xml);
    assert_eq!(d.title, some("先出现"));
    assert_eq!(d.label, some("第一个"));
    assert_eq!(d.rating, Some(2));
}

#[test]
fn the_text_is_tidied_like_every_other_note() {
    let long = "字".repeat(crate::meta::MAX_NOTE_CHARS + 10);
    let d = read(&wrapped(&format!(
        "<dc:title>\n   {long}  \n</dc:title><dc:rights>   </dc:rights>"
    )));
    let title = d.title.unwrap();
    assert_eq!(title.chars().count(), crate::meta::MAX_NOTE_CHARS + 1);
    assert!(title.ends_with('…'));
    assert_eq!(d.rights, None);
}

/// 数据来自外部文件：从任何地方截断，都不能 panic。
#[test]
fn a_truncated_packet_gives_what_was_read_so_far() {
    for end in 0..=PACKET.len() {
        // 在字符中间截断也要受得了
        let _ = parse(&PACKET.as_bytes()[..end]);
    }
    let before_the_lists = PACKET.find("<dc:title>").unwrap();
    let d = parse(&PACKET.as_bytes()[..before_the_lists]);
    assert_eq!(d.rating, Some(4));
    assert_eq!(d.title, None);
}

#[test]
fn mangled_markup_does_not_panic() {
    for xml in [
        "<",
        "<<<<",
        "<a",
        "<a b",
        "<a b=",
        "<a b=\"",
        "<a b='c",
        "<!--",
        "<![CDATA[",
        "<?",
        "</",
        "</>",
        "<>",
        "< >",
        "&",
        "&#",
        "&#x;",
        "<a>&#99999999999;</a>",
        "<rdf:RDF><rdf:Description xmp:Rating=",
        "<rdf:RDF><rdf:Description><dc:title><rdf:Alt><rdf:li",
        "</a></b></c></rdf:RDF></rdf:Description>",
    ] {
        let _ = read(xml);
    }
}

#[test]
fn absurd_nesting_and_huge_lists_are_bounded() {
    // 十万层嵌套：不读，也不会栈溢出
    let deep = "<a>".repeat(100_000);
    assert_eq!(read(&deep), Descriptive::default());
    let deep_in_a_property = wrapped(&format!("<dc:title>{}</dc:title>", "<b>".repeat(50_000)));
    let _ = read(&deep_in_a_property);
    // 一万个关键词：只收前 MAX_ITEMS 个
    let many = "<rdf:li>词</rdf:li>".repeat(10_000);
    let d = read(&wrapped(&format!(
        "<dc:subject><rdf:Bag>{many}</rdf:Bag></dc:subject>"
    )));
    assert_eq!(d.keywords.len(), MAX_ITEMS);
}

#[test]
fn a_property_that_is_cut_off_is_not_reported() {
    // 文件在属性元素中间结束：半截的值不当真
    let xml = r#"<rdf:RDF><rdf:Description xmp:Rating="3"><dc:title>只写了一半"#;
    let d = read(xml);
    assert_eq!(d.rating, Some(3));
    assert_eq!(d.title, None);
}

#[test]
fn strip_location_erases_gps_and_place_fields() {
    let mut data = PACKET.as_bytes().to_vec();
    // 加一对 GPS 字段：属性写法与元素写法各一
    let extra = data.len();
    data.extend_from_slice(
        b"<rdf:Description exif:GPSLatitude=\"31.23,117.45\" exif:GPSLongitude=\"121.47\"><exif:GPSAltitude>15.5</exif:GPSAltitude></rdf:Description>",
    );
    let _ = extra;
    let len = data.len();
    strip_location(&mut data);
    assert_eq!(data.len(), len, "长度不变");
    let text = String::from_utf8_lossy(&data);
    assert!(!text.contains("31.23"), "纬度数字没了");
    assert!(!text.contains("121.47"), "经度数字没了");
    assert!(!text.contains("15.5"), "高度数字没了");
    assert!(
        !text.contains(">China<") && !text.contains("=\"China\""),
        "国家没了"
    );
    assert!(!text.contains("Shanghai"), "城市与州没了");
    assert!(!text.contains("The Bund"), "地点没了");
    // 结构完好：标签与引号都在
    assert!(text.contains("exif:GPSLatitude=\""), "字段名还在，值空了");
    assert!(text.contains("photoshop:Country=\""), "");
    // 不是位置的字段完好
    let d = parse(&data);
    assert_eq!(d.rating, Some(4));
    assert_eq!(d.headline.as_deref(), Some("外滩的黄昏"));
    assert_eq!(d.authors, ["张三", "李四"]);
}

#[test]
fn strip_location_survives_broken_input() {
    strip_location(&mut []);
    strip_location(&mut b"junk".to_vec());
    // 引号不闭合、元素不闭合：不 panic，不越界
    strip_location(&mut b"exif:GPSLatitude=\"31.23".to_vec());
    strip_location(&mut b"<exif:GPSLatitude>31.23".to_vec());
    // 没有位置字段的：一字节不动
    let plain = b"<dc:title>hello</dc:title>".to_vec();
    let mut copy = plain.clone();
    strip_location(&mut copy);
    assert_eq!(copy, plain);
    // 闭合标签里的名字不是字段：跟在后面的内容（哪怕不是空白）一点不抹
    let mixed = b"<exif:GPSLatitude>1.5</exif:GPSLatitude>keep-me<dc:title>x</dc:title>".to_vec();
    let mut m = mixed.clone();
    strip_location(&mut m);
    let text = String::from_utf8_lossy(&m);
    assert!(text.contains("keep-me"), "闭合标签之后的内容完好");
    assert!(!text.contains("1.5"), "值还是抹了");
}
