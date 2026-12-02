use super::*;

/// 只跑一轮、不设限的方案（不受环境变量影响）。
fn plan() -> Plan {
    Plan {
        first: 0,
        rounds: 1,
        thin: 1,
        peak: PEAK_MIB << 20,
        slow: SLOW,
        rss: None,
        words: &[],
    }
}

#[test]
fn mutations_are_reproducible_and_actually_change_the_data() {
    let original: Vec<u8> = (0..200u8).collect();
    let collect = |seed: u64, thin: usize, fixed: bool| {
        let mut seen: Vec<(String, Vec<u8>)> = Vec::new();
        mutate(
            &original,
            &mut Rng::new(seed),
            thin,
            fixed,
            &[],
            &mut |edit, data| {
                seen.push((format!("{edit:?}"), data.to_vec()));
            },
        );
        seen
    };
    let (a, b) = (collect(7, 1, true), collect(7, 1, true));
    assert_eq!(a, b, "同一个种子应得到同一批变异");
    assert_ne!(a, collect(8, 1, true), "换种子应得到另一批");
    assert!(a.len() > 1500, "变异太少：{}", a.len());
    // 随机取的新值偶尔恰好等于旧值，所以允许极少数“没改动”的，但不能成批
    let unchanged = a.iter().filter(|(_, data)| *data == original).count();
    assert!(unchanged * 100 < a.len(), "{unchanged} 个变异什么也没改");
    // 稀疏模式：各类变异都还在，只是各取一部分
    let thin = collect(7, HEAVY_THIN, true);
    assert!(
        thin.len() * 4 < a.len() && thin.len() > 100,
        "稀疏后 {} 个，全量 {} 个",
        thin.len(),
        a.len()
    );
    let kinds = |seen: &[(String, Vec<u8>)]| {
        let mut names: Vec<&str> = seen
            .iter()
            .map(|(edit, _)| edit.split(' ').next().unwrap_or_default())
            .collect();
        names.sort_unstable();
        names.dedup();
        names.len()
    };
    assert_eq!(kinds(&thin), kinds(&a), "稀疏后有的变异种类消失了");
    // 不做“固定”的几批时，剩下的是随机的那些（逐个长度截断与文件头翻转没有了）
    let random_only = collect(7, 1, false);
    assert!(random_only.len() < a.len() - 500, "{}", random_only.len());
    assert!(
        random_only
            .iter()
            .all(|(edit, _)| !edit.starts_with("Cut") && !edit.starts_with("Flip")),
        "固定的变异不该出现"
    );
}

#[test]
fn a_dictionary_adds_its_words_without_disturbing_the_other_mutations() {
    let original = b"key = \"value\"\n[table]\n".to_vec();
    let words: [&[u8]; 3] = [b"\"\"\"", "é".as_bytes(), b"[["];
    let collect = |words: &[&[u8]]| {
        let mut seen: Vec<(String, Vec<u8>)> = Vec::new();
        mutate(
            &original,
            &mut Rng::new(3),
            1,
            true,
            words,
            &mut |edit, data| seen.push((format!("{edit:?}"), data.to_vec())),
        );
        seen
    };
    let plain = collect(&[]);
    assert!(plain.iter().all(|(edit, _)| !edit.starts_with("Word")));
    let (from_words, rest): (Vec<_>, Vec<_>) = collect(&words)
        .into_iter()
        .partition(|(edit, _)| edit.starts_with("Word"));
    assert_eq!(rest, plain, "词典不该改动原来的那些变异");
    assert_eq!(from_words.len(), 2 * WORDS);
    for word in words {
        assert!(
            from_words
                .iter()
                .any(|(_, data)| data.windows(word.len()).any(|at| at == word)),
            "{word:?} 一次也没出现"
        );
    }
    let (inserted, covered): (Vec<_>, Vec<_>) = from_words
        .iter()
        .partition(|(edit, _)| edit.contains("over: false"));
    assert_eq!((inserted.len(), covered.len()), (WORDS, WORDS));
    assert!(
        inserted.iter().all(|(_, data)| data.len() > original.len()),
        "插进去总是变长"
    );
}

#[test]
fn no_more_checks_run_at_once_than_there_are_cores() {
    // 别的模糊测试也在领名额，这里只能断言“从不超过上限”，不能断言“一定排上队”
    let inside = AtomicUsize::new(0);
    let most = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..cores() * 4 {
            scope.spawn(|| {
                let _turn = Turn::wait();
                let now = inside.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(5));
                inside.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    assert!(most.load(Ordering::SeqCst) <= cores());
}

#[test]
fn a_machine_short_of_memory_gets_fewer_checks_at_once() {
    const GIB: u64 = 1 << 30;
    // 3 个核、7 GiB 的虚拟机：每份检查最多 2.5 GiB，撑得起两份
    assert_eq!(checks_at_once(3, Some(7 * GIB), PEAK_MIB), 2);
    // 内存宽裕就只看核数，核再多也不超过 8
    assert_eq!(checks_at_once(4, Some(16 * GIB), PEAK_MIB), 4);
    assert_eq!(checks_at_once(64, Some(512 * GIB), PEAK_MIB), 8);
    // 量不到内存就当宽裕
    assert_eq!(checks_at_once(6, None, PEAK_MIB), 6);
    // 内存再少，也总得有一份在跑
    assert_eq!(checks_at_once(8, Some(GIB), PEAK_MIB), 1);
    assert_eq!(checks_at_once(8, Some(0), PEAK_MIB), 1);
    assert_eq!(checks_at_once(0, None, PEAK_MIB), 1);
}

#[test]
fn macos_counts_each_check_twice() {
    const GIB: u64 = 1 << 30;
    assert_eq!(
        per_check_mib(),
        if cfg!(target_os = "macos") {
            2 * PEAK_MIB
        } else {
            PEAK_MIB
        }
    );
    // CI 里 7 GiB 的 macOS 虚拟机一次只做一份；16 GiB 的能做三份
    assert_eq!(checks_at_once(3, Some(7 * GIB), 2 * PEAK_MIB), 1);
    assert_eq!(checks_at_once(8, Some(16 * GIB), 2 * PEAK_MIB), 3);
}

#[test]
fn the_watchdog_line_is_only_moved_on_macos() {
    const GIB: u64 = 1 << 30;
    if cfg!(target_os = "macos") {
        // 7 GiB 的机器：线在 7/8 处，比默认的 5 GiB 高；内存更大线跟着抬高
        assert_eq!(default_ceiling(Some(7 * GIB)), (7 * GIB / 8 * 7) as usize);
        assert_eq!(default_ceiling(Some(64 * GIB)), (64 * GIB / 8 * 7) as usize);
        // 内存小的机器也不会把线压到默认值以下；量不到内存就用默认值
        assert_eq!(default_ceiling(Some(4 * GIB)), RSS_CAP);
        assert_eq!(default_ceiling(None), RSS_CAP);
    } else {
        assert_eq!(default_ceiling(Some(7 * GIB)), RSS_CAP);
        assert_eq!(default_ceiling(Some(512 * GIB)), RSS_CAP);
        assert_eq!(default_ceiling(None), RSS_CAP);
    }
}

#[test]
fn a_panic_a_complaint_and_slowness_are_each_reported_once_per_kind() {
    let sample = Sample::new("x.bin", (0..=255u8).collect());
    let check = |_: &Sample, data: &[u8]| match data.len() {
        3 => panic!("下标 {} 越界", data.len()),
        5 => Err("解出来的东西自相矛盾".to_string()),
        _ => Ok(()),
    };
    let found = fuzz(std::slice::from_ref(&sample), plan(), &check);
    assert_eq!(
        found.len(),
        2,
        "{:?}",
        found.iter().map(|f| &f.why).collect::<Vec<_>>()
    );
    assert!(found
        .iter()
        .any(|f| f.why.contains("越界") && f.why.contains("tests.rs")));
    assert!(found.iter().any(|f| f.why.contains("自相矛盾")));
    // 同一个长度（截成 3 个字节）只会出现一次，同类问题合并计数
    assert!(found.iter().all(|f| f.times >= 1));
    assert!(found.iter().all(|f| f.dump.exists()));
    // 报告里有样本名、变异、原因与数据的位置
    let report = std::panic::catch_unwind(|| assert_clean(&found)).unwrap_err();
    let text = report.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(
        text.contains("x.bin") && text.contains("发现 2 类问题"),
        "{text}"
    );

    let slow = Plan {
        slow: Duration::from_millis(30),
        ..plan()
    };
    let nap = |_: &Sample, data: &[u8]| {
        if data.len() == 4 {
            thread::sleep(Duration::from_millis(80));
        }
        Ok(())
    };
    let found = fuzz(std::slice::from_ref(&sample), slow, &nap);
    assert_eq!(found.len(), 1);
    assert!(found[0].why.contains("超过"), "{}", found[0].why);
}

#[test]
fn memory_use_is_measured_and_a_big_appetite_is_reported() {
    let (_, small) = measure(|| vec![0u8; 1 << 20].len());
    assert!((1 << 20..4 << 20).contains(&small), "{small}");
    // 峰值不是结束时的用量：用完就还的也算
    let (_, spike) = measure(|| {
        let big = vec![1u8; 8 << 20];
        std::hint::black_box(big.len());
    });
    assert!(spike >= 8 << 20, "{spike}");
    let (_, nothing) = measure(|| 1 + 1);
    assert!(nothing < 4096, "{nothing}");

    let sample = Sample::new("y.bin", vec![0; 64]);
    let greedy = |_: &Sample, data: &[u8]| {
        if data.len() == 7 {
            std::hint::black_box(vec![9u8; 6 << 20]);
        }
        Ok(())
    };
    let strict = Plan {
        peak: 4 << 20,
        ..plan()
    };
    let found = fuzz(std::slice::from_ref(&sample), strict, &greedy);
    assert_eq!(found.len(), 1);
    assert!(found[0].why.contains("内存峰值"), "{}", found[0].why);
    assert!(fuzz(std::slice::from_ref(&sample), plan(), &greedy).is_empty());
}

#[test]
fn files_in_picks_what_is_wanted_and_skips_the_rest() {
    let dir = std::env::temp_dir().join(format!("pikna-fuzz-files-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("b.jpg"), [1, 2, 3]).unwrap();
    fs::write(dir.join("a.jpg"), [4]).unwrap();
    fs::write(dir.join("c.txt"), [5]).unwrap();
    let got = files_in(&dir, |name| name.ends_with(".jpg"));
    let names: Vec<&str> = got.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["a.jpg", "b.jpg"], "排好序，不含子目录与别的类型");
    assert_eq!(got[1].data, [1, 2, 3]);
    assert!(files_in(&dir.join("nope"), |_| true).is_empty());
    assert_eq!(extension("A.TAR.GZ").as_deref(), Some("gz"));
    assert_eq!(extension("noext"), None);
    let _ = fs::remove_dir_all(&dir);
}
