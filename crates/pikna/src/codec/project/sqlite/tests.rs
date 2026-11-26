use super::*;

/// 手工拼的库：`pages` 页，每页 `page_size` 字节，先只写了魔数、页大小与文本编码（UTF-8）。
struct Built {
    data: Vec<u8>,
    page_size: usize,
}

impl Built {
    fn new(page_size: usize, pages: usize) -> Self {
        let mut data = vec![0u8; page_size * pages];
        data[..16].copy_from_slice(MAGIC);
        let size = if page_size == 65536 {
            1
        } else {
            page_size as u16
        };
        data[16..18].copy_from_slice(&size.to_be_bytes());
        data[56..60].copy_from_slice(&1u32.to_be_bytes());
        Self { data, page_size }
    }

    /// 第 `number` 页（从 1 数起）的可写部分。
    fn page(&mut self, number: usize) -> &mut [u8] {
        let at = (number - 1) * self.page_size;
        &mut self.data[at..at + self.page_size]
    }

    /// 页头：类型与单元数；第 1 页的页头在 100 字节的文件头之后，返回页头的起点。
    fn header(&mut self, number: usize, kind: u8, cells: u16) -> usize {
        let base = if number == 1 { 100 } else { 0 };
        let page = self.page(number);
        page[base] = kind;
        page[base + 3..base + 5].copy_from_slice(&cells.to_be_bytes());
        base
    }

    fn put(&mut self, number: usize, at: usize, bytes: &[u8]) {
        self.page(number)[at..at + bytes.len()].copy_from_slice(bytes);
    }

    fn open(&self) -> Database<'_> {
        Database::open(&self.data).unwrap()
    }
}

fn put_varint(mut value: u64) -> Vec<u8> {
    assert!(value < 1 << 56);
    let mut bytes = vec![(value & 0x7F) as u8];
    value >>= 7;
    while value > 0 {
        bytes.push((value & 0x7F) as u8 | 0x80);
        value >>= 7;
    }
    bytes.reverse();
    bytes
}

fn error_of<T>(result: Result<T, String>) -> String {
    match result {
        Err(why) => why,
        Ok(_) => panic!("本该失败"),
    }
}

// ───────────────────────────── 零件 ─────────────────────────────

#[test]
fn varints_are_big_endian_seven_bits_at_a_time() {
    assert_eq!(varint(&[0x00]), Some((0, 1)));
    assert_eq!(varint(&[0x7F, 0xAA]), Some((127, 1)));
    assert_eq!(varint(&[0x81, 0x00]), Some((128, 2)));
    assert_eq!(varint(&[0xFF, 0x7F]), Some((16383, 2)));
    assert_eq!(varint(&[0x81, 0x80, 0x00]), Some((16384, 3)));
    // 第 9 个字节的 8 位全用，整个值是 64 位
    assert_eq!(varint(&[0xFF; 9]), Some((u64::MAX, 9)));
    assert_eq!(varint(&[0xFF; 20]), Some((u64::MAX, 9)));
    // 没写完的与空的
    assert_eq!(varint(&[0x80]), None);
    assert_eq!(varint(&[0xFF; 8]), None);
    assert_eq!(varint(&[]), None);
    for value in [0u64, 1, 127, 128, 300, 16383, 16384, 1 << 40, (1 << 56) - 1] {
        let bytes = put_varint(value);
        assert_eq!(varint(&bytes), Some((value, bytes.len())), "{value}");
    }
}

#[test]
fn signed_big_endian_integers_extend_their_sign() {
    assert_eq!(be_signed(&[]), 0);
    assert_eq!(be_signed(&[0x7F]), 127);
    assert_eq!(be_signed(&[0xFF]), -1);
    assert_eq!(be_signed(&[0x80]), -128);
    assert_eq!(be_signed(&[0x01, 0x00]), 256);
    assert_eq!(be_signed(&[0x80, 0x00]), -32768);
    assert_eq!(be_signed(&[0xFF; 8]), -1);
    assert_eq!(
        be_signed(&[0x7F, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]),
        i64::MAX
    );
    assert_eq!(be_signed(&[0x80, 0, 0, 0, 0, 0, 0, 0]), i64::MIN);
}

#[test]
fn a_record_splits_into_its_columns() {
    // 头：长度 9（含自己），八列的类型码；然后是各列的数据
    let mut record = vec![9, 0, 1, 2, 8, 9, 17, 18, 7];
    record.extend([0x07]); // 类型 1：1 字节整数
    record.extend([0x01, 0x00]); // 类型 2：2 字节整数
    record.extend(b"ab"); // 类型 17：2 字节文本
    record.extend([1, 2, 3]); // 类型 18：3 字节 BLOB
    record.extend([0; 8]); // 类型 7：浮点数
    assert_eq!(
        columns(&record),
        Some(vec![
            Value::Null,
            Value::Int(7),
            Value::Int(256),
            Value::Int(0),
            Value::Int(1),
            Value::Text(b"ab"),
            Value::Blob(&[1, 2, 3]),
            Value::Other,
        ])
    );
}

#[test]
fn a_broken_record_is_refused_not_misread() {
    // 保留的类型码 10、11
    assert_eq!(columns(&[2, 10]), None);
    assert_eq!(columns(&[2, 11]), None);
    // 数据比头里说的短
    assert_eq!(columns(&[3, 1, 2, 7]), None);
    assert_eq!(columns(&[2, 18, 1, 2]), None);
    // 头比整条记录还长、头长度本身没写完
    assert_eq!(columns(&[200, 1]), None);
    assert_eq!(columns(&[0x80]), None);
    assert_eq!(columns(&[]), None);
    // 头里的列数超过上限（头长度的变长整数占 2 字节，其后每列一个类型码）
    let count = MAX_COLUMNS + 1;
    let mut many = put_varint(2 + count as u64);
    assert_eq!(many.len(), 2);
    many.extend(vec![0u8; count]);
    assert_eq!(columns(&many), None);
    // 刚好到上限的还读得
    let mut limit = put_varint(2 + MAX_COLUMNS as u64);
    limit.extend(vec![0u8; MAX_COLUMNS]);
    assert_eq!(columns(&limit).map(|row| row.len()), Some(MAX_COLUMNS));
}

#[test]
fn how_much_of_a_row_stays_in_its_page() {
    let big = Built::new(4096, 1);
    let db = big.open();
    assert_eq!(db.local_size(0), 0);
    assert_eq!(db.local_size(4061), 4061);
    // 刚超过上限：只留最小的一份（M = 489），其余放溢出页
    assert_eq!(db.local_size(4062), 489);
    assert_eq!(db.local_size(4200), 489);
    // K = M + (P − M) % (U − 4) 放得下，就按 K 留
    assert_eq!(db.local_size(8000), 3908);
    let small = Built::new(512, 1);
    let db = small.open();
    assert_eq!(db.local_size(477), 477);
    assert_eq!(db.local_size(900), 392);
    assert_eq!(db.local_size(1000), 39);
}

// ───────────────────────────── 打开 ─────────────────────────────

#[test]
fn only_sound_headers_open() {
    assert!(Database::open(&Built::new(4096, 2).data).is_ok());
    assert!(Database::open(&Built::new(65536, 1).data).is_ok());
    assert!(Database::open(&Built::new(512, 1).data).is_ok());
    // 太短、魔数不对
    assert!(error_of(Database::open(&[0; 99])).contains("不是 SQLite"));
    let mut built = Built::new(4096, 2);
    built.data[0] = b'X';
    assert!(error_of(Database::open(&built.data)).contains("不是 SQLite"));
    // 页大小不是 512 到 65536 的 2 的幂
    for size in [0u16, 256, 1000, 513, 3000] {
        let mut built = Built::new(4096, 2);
        built.data[16..18].copy_from_slice(&size.to_be_bytes());
        assert!(Database::open(&built.data).is_err(), "{size}");
    }
    // 页尾保留得太多，每页剩不到 480 字节
    let mut built = Built::new(512, 2);
    built.data[20] = 40;
    assert!(Database::open(&built.data).is_err());
    // UTF-16
    for encoding in [2u32, 3, 4, 0xFFFF_FFFF] {
        let mut built = Built::new(4096, 2);
        built.data[56..60].copy_from_slice(&encoding.to_be_bytes());
        let why = error_of(Database::open(&built.data));
        assert!(why.contains("UTF-8"), "{encoding}: {why}");
    }
    // 编码没写（0）按 UTF-8
    let mut built = Built::new(4096, 2);
    built.data[56..60].copy_from_slice(&0u32.to_be_bytes());
    assert!(Database::open(&built.data).is_ok());
    // 连一整页都没有
    let short = Built::new(4096, 1);
    assert!(error_of(Database::open(&short.data[..200])).contains("不完整"));
}

// ───────────────────────────── 遍历 ─────────────────────────────

#[test]
fn a_tree_that_points_back_at_itself_ends_in_an_error() {
    let mut built = Built::new(512, 4);
    // 第 1 页：内部页，一个单元，左子页与最右的子页都是第 1 页自己
    let base = built.header(1, 0x05, 1);
    built.put(1, base + RIGHT_CHILD_AT, &1u32.to_be_bytes());
    built.put(1, base + INTERIOR_HEADER, &200u16.to_be_bytes());
    built.put(1, 200, &1u32.to_be_bytes());
    let mut rows = 0;
    let why = error_of(built.open().each_row(1, |_| {
        rows += 1;
        false
    }));
    assert!(why.contains("损坏"), "{why}");
    assert_eq!(rows, 0);
    // 指向不存在的页
    let mut built = Built::new(512, 2);
    let base = built.header(1, 0x05, 0);
    built.put(1, base + RIGHT_CHILD_AT, &9u32.to_be_bytes());
    assert!(error_of(built.open().each_row(1, |_| false)).contains("不完整"));
    assert!(error_of(built.open().each_row(0, |_| false)).contains("不完整"));
}

#[test]
fn a_page_with_a_swarm_of_children_cannot_grow_the_stack_past_the_file() {
    // 一页 512 字节，指针数组能放 250 个；整个库只有 4 页，却声称有 250 个子页
    let mut built = Built::new(512, 4);
    built.header(2, 0x05, 250);
    assert!(error_of(built.open().each_row(2, |_| false)).contains("损坏"));
    // 单元数多得连指针数组都放不进一页
    let mut built = Built::new(512, 2000);
    built.header(2, 0x05, 300);
    assert!(error_of(built.open().each_row(2, |_| false)).contains("损坏"));
}

#[test]
fn trees_that_are_too_deep_or_not_tables_are_refused() {
    // 一条链：第 n 页是只有最右子页（第 n + 1 页）的内部页，链得比上限还深
    let pages = MAX_DEPTH + 6;
    let mut built = Built::new(512, pages);
    for number in 2..pages {
        built.header(number, 0x05, 0);
        built.put(number, RIGHT_CHILD_AT, &(number as u32 + 1).to_be_bytes());
    }
    assert!(error_of(built.open().each_row(2, |_| false)).contains("损坏"));
    // 索引页（0x0A、0x02）与随便什么字节都不是表的页
    for kind in [0x00u8, 0x02, 0x0A, 0xFF] {
        let mut built = Built::new(512, 2);
        built.header(2, kind, 0);
        let why = error_of(built.open().each_row(2, |_| false));
        assert!(why.contains("不是表"), "{kind:#X}: {why}");
    }
}

#[test]
fn a_cell_pointer_into_the_page_header_or_off_the_page_is_refused() {
    for pointer in [0u16, 5, 9, 512, 600, 65535] {
        let mut built = Built::new(512, 2);
        built.header(2, 0x0D, 1);
        built.put(2, LEAF_HEADER, &pointer.to_be_bytes());
        let why = error_of(built.open().each_row(2, |_| false));
        assert!(why.contains("损坏"), "{pointer}: {why}");
    }
    // 单元数多得连指针数组都放不下
    let mut built = Built::new(512, 2);
    built.header(2, 0x0D, 60000);
    assert!(error_of(built.open().each_row(2, |_| false)).contains("损坏"));
}

#[test]
fn a_row_in_a_leaf_is_read_and_a_row_too_big_is_skipped() {
    let mut built = Built::new(512, 2);
    built.header(2, 0x0D, 2);
    // 第一格：声称比上限还大的一行，跳过
    let mut huge = put_varint(MAX_PAYLOAD as u64 + 1);
    huge.extend(put_varint(1));
    built.put(2, 20, &huge);
    // 第二格：（整数 5、文本 "hi"）。头长度 3（自己加两个类型码），数据 3 字节
    let record = [3u8, 1, 17, 5, b'h', b'i'];
    let mut cell = put_varint(record.len() as u64);
    cell.extend(put_varint(2));
    cell.extend(record);
    built.put(2, 100, &cell);
    built.put(2, LEAF_HEADER, &20u16.to_be_bytes());
    built.put(2, LEAF_HEADER + 2, &100u16.to_be_bytes());
    let mut seen = Vec::new();
    built
        .open()
        .each_row(2, |row| {
            seen.push(format!("{row:?}"));
            false
        })
        .unwrap();
    assert_eq!(seen, ["[Int(5), Text([104, 105])]"]);
}

/// 第 2 页是叶子页，里面 `cells` 格，每格都声称内容有 `total` 字节、其余放在从第 3 页起的溢出链上；
/// 第 3 页的“下一页”是 `next`。
fn leaf_with_overflow(page_size: usize, cells: usize, total: usize, next: u32) -> Built {
    let mut built = Built::new(page_size, 4);
    built.header(2, 0x0D, cells as u16);
    let local = built.open().local_size(total);
    let mut cell = put_varint(total as u64);
    cell.extend(put_varint(1));
    cell.extend(vec![0u8; local]);
    cell.extend(3u32.to_be_bytes());
    let first = LEAF_HEADER + cells * 2;
    for i in 0..cells {
        let at = first + i * cell.len();
        assert!(at + cell.len() <= page_size, "样本放不下");
        built.put(2, at, &cell);
        built.put(2, LEAF_HEADER + i * 2, &(at as u16).to_be_bytes());
    }
    built.put(3, 0, &next.to_be_bytes());
    built
}

#[test]
fn an_overflow_chain_that_loops_or_runs_dry_is_refused() {
    // 内容 2 万字节，一页溢出页只装 508 字节，要走 39 页；库一共 4 页，第 3 页的“下一页”还是第 3 页：转圈
    let built = leaf_with_overflow(512, 1, 20_000, 3);
    assert!(error_of(built.open().each_row(2, |_| false)).contains("损坏"));
    // 链在要读的字节读完之前就断了（下一页写成 0）
    let built = leaf_with_overflow(512, 1, 20_000, 0);
    assert!(error_of(built.open().each_row(2, |_| false)).contains("损坏"));
    // 链指到库外
    let built = leaf_with_overflow(512, 1, 20_000, 77);
    assert!(error_of(built.open().each_row(2, |_| false)).contains("不完整"));
}

#[test]
fn rows_sharing_one_overflow_chain_run_into_the_copy_budget() {
    // 4 行都声称有 5000 字节，每行要从同一页溢出页拷 4092 字节（页 4096，一页溢出页装 4092）
    let built = leaf_with_overflow(4096, 4, 5_000, 3);
    // 默认的闸门足够宽：四行都读得成（内容全是零，拆不出列，行被略过）
    assert!(built.open().each_row(2, |_| false).is_ok());
    let mut db = built.open();
    // 刚好够四行的量，过得去；少一个字节，第四行就停
    db.assembled_limit = 4 * 4092;
    assert!(db.each_row(2, |_| false).is_ok());
    db.assembled_limit = 4 * 4092 - 1;
    let why = error_of(db.each_row(2, |_| false));
    assert!(why.contains("太多"), "{why}");
}
