use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Barrier};
use std::time::Instant;

use super::*;

/// 测试用的临时目录，用完删掉。
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "pikna-instance-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn lock(&self) -> PathBuf {
        self.0.join("instance")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn primary(claim: Claim) -> Instance {
    match claim {
        Claim::Primary(Some(instance)) => instance,
        Claim::Primary(None) => panic!("没有登记成"),
        Claim::HandedOver => panic!("文件被交给别人了"),
    }
}

/// 不带起始参数地认领。
fn claim(lock: &Path, file: Option<&Path>) -> Claim {
    super::claim(lock, file, Start::default())
}

/// 让实例开始收请求，收到的文件从返回的通道里取。
fn serve_collecting(instance: Instance) -> (Registration, Receiver<Option<PathBuf>>) {
    let (tx, rx) = mpsc::channel();
    let registration = instance
        .serve(move |file, _| tx.send(file).is_ok())
        .expect("线程起得来");
    (registration, rx)
}

/// 登记文件里现在写的端口与口令。
fn registered(lock: &Path) -> (u16, String) {
    let text = fs::read_to_string(lock).unwrap();
    let (port, token) = parse_lock(&text).unwrap_or_else(|| panic!("登记读不懂：{text:?}"));
    (port, token.to_string())
}

/// 一个已经没人在听的端口。
fn closed_port() -> u16 {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.local_addr().unwrap().port()
}

const WAIT: Duration = Duration::from_secs(3);

#[test]
fn the_second_process_hands_its_file_to_the_first() {
    let dir = TempDir::new("handover");
    let lock = dir.lock();
    let (_registration, rx) = serve_collecting(primary(claim(&lock, None)));
    assert!(lock.is_file(), "登记应当写出来了");

    let file = dir.0.join("pics").join("b.png");
    assert!(matches!(claim(&lock, Some(&file)), Claim::HandedOver));
    assert_eq!(rx.recv_timeout(WAIT).unwrap(), Some(file));
}

#[test]
fn without_a_file_the_first_is_only_asked_to_come_forward() {
    let dir = TempDir::new("forward");
    let lock = dir.lock();
    let (_registration, rx) = serve_collecting(primary(claim(&lock, None)));
    assert!(matches!(claim(&lock, None), Claim::HandedOver));
    assert_eq!(rx.recv_timeout(WAIT).unwrap(), None);
}

#[test]
fn the_start_options_travel_with_the_file_and_default_to_none() {
    let dir = TempDir::new("start");
    let lock = dir.lock();
    let (tx, rx) = mpsc::channel();
    let _registration = primary(claim(&lock, None))
        .serve(move |file, start| tx.send((file, start)).is_ok())
        .expect("线程起得来");
    let file = dir.0.join("b.png");
    let slideshow = Start {
        slideshow: true,
        ..Start::default()
    };
    assert!(matches!(
        super::claim(&lock, Some(&file), slideshow),
        Claim::HandedOver
    ));
    assert_eq!(
        rx.recv_timeout(WAIT).unwrap(),
        (Some(file.clone()), slideshow)
    );
    // 不带参数的一次：收到的是“没有参数”，不会沿用上一次的
    assert!(matches!(claim(&lock, Some(&file)), Claim::HandedOver));
    assert_eq!(
        rx.recv_timeout(WAIT).unwrap(),
        (Some(file), Start::default())
    );
    // 没有文件、只要窗口到前面，参数照样带到
    let fullscreen = Start {
        fullscreen: true,
        ..Start::default()
    };
    assert!(matches!(
        super::claim(&lock, None, fullscreen),
        Claim::HandedOver
    ));
    assert_eq!(rx.recv_timeout(WAIT).unwrap(), (None, fullscreen));
}

#[test]
fn the_request_carries_the_start_options_on_its_third_line() {
    let both = Start {
        fullscreen: true,
        edit: true,
        ..Start::default()
    };
    assert_eq!(
        request_text("tok", None, both).unwrap(),
        "pikna-open 1 tok\n\nfullscreen,edit\n"
    );
    assert_eq!(
        request_text("tok", None, Start::default()).unwrap(),
        "pikna-open 1 tok\n\n\n"
    );
}

#[test]
fn a_request_without_the_third_line_still_works_with_no_options() {
    let dir = TempDir::new("older");
    let lock = dir.lock();
    let (tx, rx) = mpsc::channel();
    let _registration = primary(claim(&lock, None))
        .serve(move |file, start| tx.send((file, start)).is_ok())
        .expect("线程起得来");
    let (port, token) = registered(&lock);
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream
        .write_all(format!("{GREETING} {token}\nC:\\a.png\n").as_bytes())
        .unwrap();
    // 老版本发完就等回答：用关掉发送方向代替等超时
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    let mut reply = String::new();
    BufReader::new(&stream).read_line(&mut reply).unwrap();
    assert_eq!(reply.trim_end(), "ok");
    assert_eq!(
        rx.recv_timeout(WAIT).unwrap(),
        (Some(PathBuf::from("C:\\a.png")), Start::default())
    );
}

#[test]
fn a_relative_path_is_made_absolute_before_it_is_sent() {
    let dir = TempDir::new("relative");
    let lock = dir.lock();
    let (_registration, rx) = serve_collecting(primary(claim(&lock, None)));
    assert!(matches!(
        claim(&lock, Some(Path::new("rel.png"))),
        Claim::HandedOver
    ));
    let got = rx.recv_timeout(WAIT).unwrap().unwrap();
    assert!(got.is_absolute(), "{got:?}");
    assert_eq!(got, std::path::absolute("rel.png").unwrap());
}

#[test]
fn a_registration_left_by_a_crash_is_taken_over() {
    let dir = TempDir::new("crash");
    let lock = dir.lock();
    fs::write(&lock, format!("{} deadbeef\n", closed_port())).unwrap();
    let (registration, _rx) = serve_collecting(primary(claim(&lock, None)));
    assert_eq!(registered(&lock).1, registration.token);
}

#[test]
fn an_unreadable_or_empty_registration_is_replaced() {
    for (tag, junk) in [("junk", "nonsense"), ("empty", ""), ("noport", "x y\n")] {
        let dir = TempDir::new(tag);
        let lock = dir.lock();
        fs::write(&lock, junk).unwrap();
        let (registration, _rx) = serve_collecting(primary(claim(&lock, None)));
        assert_eq!(registered(&lock).1, registration.token, "{junk:?}");
    }
}

#[test]
fn the_directory_is_created_when_it_does_not_exist_yet() {
    let dir = TempDir::new("mkdir");
    let lock = dir.0.join("a").join("b").join("instance");
    let (_registration, _rx) = serve_collecting(primary(claim(&lock, None)));
    assert!(lock.is_file());
}

#[test]
fn a_request_with_the_wrong_token_or_greeting_is_ignored() {
    let dir = TempDir::new("auth");
    let lock = dir.lock();
    let (_registration, rx) = serve_collecting(primary(claim(&lock, None)));
    let (port, token) = registered(&lock);
    let heads = [
        String::new(),
        "hello".to_string(),
        GREETING.to_string(),
        format!("{GREETING} "),
        format!("{GREETING} wrong"),
        format!("{GREETING}{token}"),
        format!("pikna-open 2 {token}"),
        format!("{GREETING} {token}x"),
    ];
    for head in heads {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stream
            .write_all(format!("{head}\nC:\\evil.png\n").as_bytes())
            .unwrap();
        let mut reply = String::new();
        let _ = BufReader::new(&stream).read_line(&mut reply);
        assert_eq!(reply, "", "不该有回答：{head:?}");
    }
    assert!(
        rx.recv_timeout(Duration::from_millis(200)).is_err(),
        "不合格的请求不该转给窗口"
    );
    // 之后正经的请求照常处理
    assert!(matches!(claim(&lock, None), Claim::HandedOver));
    assert_eq!(rx.recv_timeout(WAIT).unwrap(), None);
}

#[test]
fn a_request_that_goes_on_and_on_is_cut_off() {
    let dir = TempDir::new("flood");
    let lock = dir.lock();
    let (_registration, rx) = serve_collecting(primary(claim(&lock, None)));
    let (port, _) = registered(&lock);
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    // 一行没有尽头的字：读到上限就放弃，不会撑爆内存也不会卡住
    let chunk = vec![b'a'; 1 << 16];
    for _ in 0..4 {
        if stream.write_all(&chunk).is_err() {
            break;
        }
    }
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    drop(stream);
    assert!(matches!(claim(&lock, None), Claim::HandedOver));
}

#[test]
fn the_registration_is_removed_on_drop_but_only_if_still_ours() {
    let dir = TempDir::new("release");
    let lock = dir.lock();
    let (registration, _rx) = serve_collecting(primary(claim(&lock, None)));
    drop(registration);
    assert!(!lock.exists(), "自己的登记退出时要删掉");

    let (registration, _rx) = serve_collecting(primary(claim(&lock, None)));
    // 崩溃后别人接手写了新的：别删人家的
    fs::write(&lock, "4000 someone-else\n").unwrap();
    drop(registration);
    assert_eq!(fs::read_to_string(&lock).unwrap(), "4000 someone-else\n");
}

#[test]
fn an_instance_that_never_answers_is_left_alone() {
    let dir = TempDir::new("silent");
    let lock = dir.lock();
    // 一个只接受连接、从不回答的“实例”（比如那个端口后来被别的程序占了）
    let silent = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = silent.local_addr().unwrap().port();
    let theirs = format!("{port} abc\n");
    fs::write(&lock, &theirs).unwrap();

    let started = Instant::now();
    let claimed = claim_within(&lock, None, Start::default(), Duration::from_millis(200));
    assert!(matches!(claimed, Claim::Primary(None)));
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(
        fs::read_to_string(&lock).unwrap(),
        theirs,
        "别人的登记原样保留"
    );
}

#[test]
fn a_file_name_that_does_not_fit_the_protocol_is_not_handed_over() {
    let dir = TempDir::new("oddname");
    let lock = dir.lock();
    let (registration, rx) = serve_collecting(primary(claim(&lock, None)));
    let claimed = claim(&lock, Some(Path::new("a\nb.png")));
    assert!(
        matches!(claimed, Claim::Primary(None)),
        "交不过去就自己开，但不抢登记"
    );
    assert_eq!(registered(&lock).1, registration.token);
    assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
}

#[test]
fn a_window_that_is_closing_does_not_answer_so_the_newcomer_opens_itself() {
    let dir = TempDir::new("closing");
    let lock = dir.lock();
    let registration = primary(claim(&lock, None))
        .serve(|_, _| false)
        .expect("线程起得来");
    let started = Instant::now();
    assert!(matches!(claim(&lock, None), Claim::Primary(None)));
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "没有回答应当马上看出来，不用等超时"
    );
    assert_eq!(registered(&lock).1, registration.token);
}

#[test]
fn processes_starting_together_end_up_with_one_primary() {
    const N: usize = 8;
    let dir = TempDir::new("race");
    let lock = dir.lock();
    let (tx, rx) = mpsc::channel();
    let barrier = Arc::new(Barrier::new(N));
    let workers: Vec<_> = (0..N)
        .map(|i| {
            let lock = lock.clone();
            let tx = tx.clone();
            let barrier = barrier.clone();
            let file = dir.0.join(format!("{i}.png"));
            thread::spawn(move || {
                barrier.wait();
                match claim(&lock, Some(&file)) {
                    // 登记成了的，马上开始收请求，其余的在等它
                    Claim::Primary(Some(instance)) => {
                        let forward = move |f: Option<PathBuf>, _: Start| tx.send(f).is_ok();
                        (true, instance.serve(forward))
                    }
                    Claim::Primary(None) => (false, None),
                    Claim::HandedOver => (false, None),
                }
            })
        })
        .collect();
    let results: Vec<_> = workers.into_iter().map(|w| w.join().unwrap()).collect();
    let primaries = results.iter().filter(|(primary, _)| *primary).count();
    assert_eq!(primaries, 1, "只该有一个登记成功");
    // 其余的 7 个文件都交到了：收到的数量加上登记者自己那个（它不走请求）凑够 N
    let mut got = Vec::new();
    while let Ok(file) = rx.recv_timeout(Duration::from_millis(300)) {
        got.push(file.expect("每个请求都带着文件"));
    }
    assert_eq!(got.len(), N - 1, "{got:?}");
    got.sort();
    got.dedup();
    assert_eq!(got.len(), N - 1, "没有重复");
}

#[test]
fn tokens_are_long_hex_and_differ_from_each_other() {
    let (a, b) = (new_token(), new_token());
    assert_eq!(a.len(), 32);
    assert!(a.chars().all(|c| c.is_ascii_hexdigit()), "{a}");
    assert_ne!(a, b);
}

#[test]
fn the_registration_text_round_trips_and_garbage_is_refused() {
    assert_eq!(parse_lock("5000 abcd\n"), Some((5000, "abcd")));
    assert_eq!(parse_lock("65535 t\n"), Some((65535, "t")));
    for bad in [
        "",
        "\n",
        "5000 abcd",
        "0 abcd\n",
        "x abcd\n",
        "5000\n",
        "5000 \n",
        "5000 a b\n",
        "70000 a\n",
        "-1 a\n",
    ] {
        assert_eq!(parse_lock(bad), None, "{bad:?}");
    }
}

#[test]
fn only_paths_that_fit_on_one_line_are_sent() {
    let none = Start::default();
    assert_eq!(
        request_text("t", None, none).unwrap(),
        "pikna-open 1 t\n\n\n"
    );
    assert!(request_text("t", Some(Path::new("a\nb.png")), none).is_none());
    assert!(request_text("t", Some(Path::new("a\rb.png")), none).is_none());
    let text = request_text("t", Some(Path::new("rel.png")), none).unwrap();
    let absolute = std::path::absolute("rel.png").unwrap();
    assert_eq!(text, format!("pikna-open 1 t\n{}\n\n", absolute.display()));
}
