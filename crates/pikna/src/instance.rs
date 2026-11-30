//! 单实例（配置里的 `single_instance = true`）：再打开 pikna 时，把文件交给已经开着的那个，
//! 自己直接退出。
//!
//! 做法：先开着的那个在本机回环地址上监听，把端口和口令写进配置目录里的一个小文件（登记）；
//! 后来的读到它，连上去说一句“打开这个”，收到回答就可以走了。口令防的是本机上别的程序乱发
//! 请求（Unix 上文件只有当前用户读得到）。
//!
//! 出岔子一律往“照常开一个窗口”这边退：读不到登记、连不上（上次崩溃留下的残渣）就自己顶上
//! 去登记；连上了却没有得到回答（对方在退出，或者那个端口早被别的程序占了），就开自己的窗口，
//! 但不去动别人的登记。
//!
//! 同时启动的几个进程（在资源管理器里多选后回车）靠“独占创建登记文件”分出先后：
//! 只有一个创建得成，其余的读到它就把文件交过去。

use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::startup::Start;

#[cfg(test)]
mod tests;

/// 请求的第一行：问候语、协议版本，然后是口令。第二行是文件的绝对路径（可以为空）。
/// 第三行是起始参数（见 [`Start::to_wire`]，可以为空；老版本发来的请求没有这一行）。
const GREETING: &str = "pikna-open 1";
/// 回环地址上连不上就是没有人在听；用不着等久。
const CONNECT_TIMEOUT: Duration = Duration::from_millis(400);
/// 等对方回答多久。先开着的那个只要事件循环在转就会马上答。
const REPLY_TIMEOUT: Duration = Duration::from_millis(1500);
/// 服务端读一个请求最多等多久，免得一个不说话的连接堵住后面的。
const SERVE_TIMEOUT: Duration = Duration::from_secs(1);
/// 一个请求最多读这么多字节（路径再长也远不到）。
const MAX_REQUEST: u64 = 1 << 17;

/// 启动时的结果。
pub enum Claim {
    /// 文件已经交给开着的那个了，这个进程可以退出。
    HandedOver,
    /// 没有别的实例，这个进程就是“那一个”。`Some` 时窗口建好后要让它开始收请求
    /// （[`Instance::serve`]）；`None` 是登记不成（或者别人在登记着而交不过去），照常开窗口。
    Primary(Option<Instance>),
}

/// 登记好了、还没开始收请求的实例。请求在这期间来了，系统会替它排着队。
pub struct Instance {
    listener: TcpListener,
    registration: Registration,
}

/// 登记文件的主人。丢掉它就把登记删了（仍是自己的才删）。
pub struct Registration {
    path: PathBuf,
    token: String,
}

/// 试着把 `file`（没有文件就只是请对方把窗口带到前面）连同起始参数 `start` 交给已经开着的实例；
/// 没有的话就自己登记成那一个。
pub fn claim(lock: &Path, file: Option<&Path>, start: Start) -> Claim {
    claim_within(lock, file, start, REPLY_TIMEOUT)
}

fn claim_within(lock: &Path, file: Option<&Path>, start: Start, reply_timeout: Duration) -> Claim {
    let Ok(listener) = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) else {
        return Claim::Primary(None);
    };
    let Ok(port) = listener.local_addr().map(|a| a.port()) else {
        return Claim::Primary(None);
    };
    if let Some(dir) = lock.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let token = new_token();
    let text = format!("{port} {token}\n");
    // 多试几轮：别人刚好退出、残渣被清掉之后要再争一次
    for _ in 0..3 {
        match create_lock(lock, &text) {
            Ok(()) => {
                let registration = Registration {
                    path: lock.to_path_buf(),
                    token,
                };
                return Claim::Primary(Some(Instance {
                    listener,
                    registration,
                }));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            // 写不了（目录只读之类）：不用单实例了
            Err(_) => return Claim::Primary(None),
        }
        // 文件在读的当口没了：对方刚退出，回头再争
        let Some(existing) = read_lock(lock) else {
            continue;
        };
        if let Some((other_port, other_token)) = parse_lock(&existing) {
            match deliver(other_port, other_token, file, start, reply_timeout) {
                Delivery::Delivered => return Claim::HandedOver,
                Delivery::Alive => return Claim::Primary(None),
                Delivery::Absent => {}
            }
        }
        // 没有活着的主人（崩溃留下的，或读不懂的）：清掉再争。只清自己看过的那一份，
        // 免得误删刚接手的新登记。
        if read_lock(lock).as_deref() == Some(existing.as_str()) {
            let _ = fs::remove_file(lock);
        }
    }
    Claim::Primary(None)
}

impl Instance {
    /// 开始收请求：每来一个就调用 `forward`（要打开的文件，`None` 是只要把窗口带到前面；
    /// 以及起始参数）。`forward` 返回假（窗口已经在关了）就不回答，对方会自己去开。
    ///
    /// 返回的 [`Registration`] 留到程序要退出时再丢；起不来线程就取消登记，返回 `None`。
    pub fn serve(
        self,
        forward: impl Fn(Option<PathBuf>, Start) -> bool + Send + 'static,
    ) -> Option<Registration> {
        let Instance {
            listener,
            registration,
        } = self;
        let token = registration.token.clone();
        thread::Builder::new()
            .name("pikna-instance".into())
            .spawn(move || accept_loop(&listener, &token, &forward))
            .ok()
            .map(|_| registration)
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        let ours = read_lock(&self.path)
            .is_some_and(|text| parse_lock(&text).is_some_and(|(_, token)| token == self.token));
        if ours {
            let _ = fs::remove_file(&self.path);
        }
    }
}

// ---------- 服务端 ----------

fn accept_loop(
    listener: &TcpListener,
    token: &str,
    forward: &dyn Fn(Option<PathBuf>, Start) -> bool,
) {
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => answer(&stream, token, forward),
            // 偶发的失败（句柄一时不够之类）：歇一下再等，别空转
            Err(_) => thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn answer(stream: &TcpStream, token: &str, forward: &dyn Fn(Option<PathBuf>, Start) -> bool) {
    let Some((file, start)) = read_request(stream, token) else {
        return;
    };
    if forward(file, start) {
        let mut out = stream;
        let _ = out.write_all(b"ok\n");
    }
}

/// 读一个请求：问候语与口令对得上，才算数。外层 `None` 是请求不合格；
/// 里面的文件是 `None` 是请求合格但没有文件。
fn read_request(stream: &TcpStream, token: &str) -> Option<(Option<PathBuf>, Start)> {
    stream.set_read_timeout(Some(SERVE_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(SERVE_TIMEOUT)).ok()?;
    let mut reader = BufReader::new(stream.take(MAX_REQUEST));
    let mut head = String::new();
    reader.read_line(&mut head).ok()?;
    let mut file = String::new();
    reader.read_line(&mut file).ok()?;
    let sent = head.trim_end().strip_prefix(GREETING)?.strip_prefix(' ')?;
    if sent != token {
        return None;
    }
    // 起始参数这一行是后加的：没有（老版本发来的）或读不出来都当没有参数
    let mut options = String::new();
    let _ = reader.read_line(&mut options);
    let file = file.trim_end_matches(['\r', '\n']);
    Some((
        (!file.is_empty()).then(|| PathBuf::from(file)),
        Start::from_wire(options.trim_end()),
    ))
}

// ---------- 客户端 ----------

enum Delivery {
    /// 对方收下了。
    Delivered,
    /// 对方在，但这次没交成（回答不上来，或者文件的名字没法写进请求）。
    Alive,
    /// 没有人在听。
    Absent,
}

fn deliver(
    port: u16,
    token: &str,
    file: Option<&Path>,
    start: Start,
    reply_timeout: Duration,
) -> Delivery {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) else {
        return Delivery::Absent;
    };
    let Some(request) = request_text(token, file, start) else {
        return Delivery::Alive;
    };
    if stream.set_read_timeout(Some(reply_timeout)).is_err()
        || stream.set_write_timeout(Some(reply_timeout)).is_err()
        || stream.write_all(request.as_bytes()).is_err()
    {
        return Delivery::Alive;
    }
    let mut reply = String::new();
    match BufReader::new(&stream).read_line(&mut reply) {
        Ok(_) if reply.trim_end() == "ok" => Delivery::Delivered,
        _ => Delivery::Alive,
    }
}

/// 要发出去的请求；文件的路径得是合法的 Unicode 且不含换行，否则这一行协议装不下。
fn request_text(token: &str, file: Option<&Path>, start: Start) -> Option<String> {
    let path = match file {
        None => String::new(),
        Some(file) => {
            // 对方的当前目录和这里不一样，相对路径得在这边先摆成绝对的
            let absolute = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
            let text = absolute.to_str()?;
            if text.contains(['\n', '\r']) {
                return None;
            }
            text.to_string()
        }
    };
    Some(format!("{GREETING} {token}\n{path}\n{}\n", start.to_wire()))
}

// ---------- 登记文件 ----------

/// 独占地建出登记文件并写入内容；已经有了就是 `AlreadyExists`。
fn create_lock(path: &Path, text: &str) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(path)?;
    if let Err(e) = file.write_all(text.as_bytes()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(e);
    }
    Ok(())
}

/// 读登记文件；文件不在是 `None`。刚建出来还没写进内容的（空的）等一下再读。
fn read_lock(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    if !text.is_empty() {
        return Some(text);
    }
    thread::sleep(Duration::from_millis(50));
    fs::read_to_string(path).ok()
}

/// 登记文件的内容：`端口 口令`。
fn parse_lock(text: &str) -> Option<(u16, &str)> {
    let (port, token) = text.strip_suffix('\n')?.split_once(' ')?;
    let token = Some(token).filter(|t| !t.is_empty() && !t.contains(char::is_whitespace))?;
    Some((port.parse().ok().filter(|&p| p != 0)?, token))
}

/// 一个猜不到的口令：系统给每个哈希器随机的密钥，再掺进进程号和时间。
fn new_token() -> String {
    let mut token = String::with_capacity(32);
    for salt in 0..2u8 {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u8(salt);
        hasher.write_u32(std::process::id());
        if let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) {
            hasher.write_u128(now.as_nanos());
        }
        token.push_str(&format!("{:016x}", hasher.finish()));
    }
    token
}
