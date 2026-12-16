"""Windows 的小工具（只用 ctypes 与 Pillow）：找进程的窗口、提到前台、发键盘与鼠标、截图。

截图脚本只在 Windows 上跑；别的系统上导入这个模块就会失败，这是有意的。
所有坐标都是物理像素（脚本自己声明了 DPI 感知，与 Pikna 一致）。

注入的手艺：键盘与普通鼠标消息直接 post 进窗口队列（钩子、输入法、焦点都影响不到），
修饰键与拖动要用真输入（SendInput / mouse_event / SetCursorPos）——winit 的修饰键状态读真实键盘，
系统的拖窗口模态环也只认真输入。posted 的双击尤其不可靠：真指针停着不动时，窗口变形
（进全屏、随图缩放）会让 Windows 给窗口补发真实的鼠标移动，与 posted 消息在队列里交错，
把程序里“双击第一下”的指针位置冲掉，双击就判不出来（实测踩过：窗口化时好好的，全屏里必失败）。
涉及双击、拖动、全屏切换的验证序列，一律用真输入。
"""
from __future__ import annotations

import ctypes
import ctypes.wintypes as wt
import time
from dataclasses import dataclass

from PIL import Image

user32 = ctypes.windll.user32
kernel32 = ctypes.windll.kernel32
gdi32 = ctypes.windll.gdi32
dwmapi = ctypes.windll.dwmapi

# 逐显示器 DPI 感知（Per Monitor V2）：老式 SetProcessDPIAware 只是“系统感知”，
# 窗口落到缩放比例与主屏不同的显示器上时，API 报的坐标仍按主屏缩放虚拟化，
# 而截图是真实物理像素——两套坐标差着一个倍数，探针会扫错地方（实测踩过）。
# 老 API 失败（已经在别处声明过感知）也不碍事，能声明到哪个算哪个。
try:
    user32.SetProcessDpiAwarenessContext(ctypes.c_size_t(-4))  # DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
except OSError:
    user32.SetProcessDPIAware()

WNDENUMPROC = ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
user32.EnumWindows.argtypes = [WNDENUMPROC, wt.LPARAM]
user32.GetForegroundWindow.restype = wt.HWND
user32.GetWindowTextW.argtypes = [wt.HWND, wt.LPWSTR, ctypes.c_int]
user32.GetClassNameW.argtypes = [wt.HWND, wt.LPWSTR, ctypes.c_int]
user32.GetWindowThreadProcessId.argtypes = [wt.HWND, ctypes.POINTER(wt.DWORD)]
user32.IsWindowVisible.argtypes = [wt.HWND]
user32.GetWindowRect.argtypes = [wt.HWND, ctypes.POINTER(wt.RECT)]
user32.GetClientRect.argtypes = [wt.HWND, ctypes.POINTER(wt.RECT)]
user32.ClientToScreen.argtypes = [wt.HWND, ctypes.POINTER(wt.POINT)]
user32.SetForegroundWindow.argtypes = [wt.HWND]
user32.BringWindowToTop.argtypes = [wt.HWND]
user32.ShowWindow.argtypes = [wt.HWND, ctypes.c_int]
user32.AttachThreadInput.argtypes = [wt.DWORD, wt.DWORD, wt.BOOL]
user32.PostMessageW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM]
user32.SendMessageW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM]
dwmapi.DwmGetWindowAttribute.argtypes = [wt.HWND, wt.DWORD, ctypes.c_void_p, wt.DWORD]
user32.SetWindowPos.argtypes = [wt.HWND, wt.HWND, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int, wt.UINT]
user32.PrintWindow.argtypes = [wt.HWND, wt.HDC, wt.UINT]
user32.GetWindowDC.argtypes = [wt.HWND]
user32.GetWindowDC.restype = wt.HDC
user32.ReleaseDC.argtypes = [wt.HWND, wt.HDC]
gdi32.CreateCompatibleDC.argtypes = [wt.HDC]
gdi32.CreateCompatibleDC.restype = wt.HDC
gdi32.CreateCompatibleBitmap.argtypes = [wt.HDC, ctypes.c_int, ctypes.c_int]
gdi32.CreateCompatibleBitmap.restype = wt.HBITMAP
gdi32.SelectObject.argtypes = [wt.HDC, wt.HGDIOBJ]
gdi32.GetDIBits.argtypes = [wt.HDC, wt.HBITMAP, wt.UINT, wt.UINT, ctypes.c_void_p, ctypes.c_void_p, wt.UINT]
gdi32.DeleteObject.argtypes = [wt.HGDIOBJ]
gdi32.DeleteDC.argtypes = [wt.HDC]

# 控制台窗口不是要截的东西
CONSOLE_CLASSES = {"ConsoleWindowClass", "CASCADIA_HOSTING_WINDOW_CLASS", "PseudoConsoleWindow"}


@dataclass
class Win:
    hwnd: int
    visible: bool
    rect: tuple[int, int, int, int]  # 屏幕坐标：左、上、右、下
    cls: str
    title: str

    @property
    def width(self) -> int:
        return self.rect[2] - self.rect[0]

    @property
    def height(self) -> int:
        return self.rect[3] - self.rect[1]


def _text(fn, hwnd) -> str:
    buf = ctypes.create_unicode_buffer(256)
    fn(hwnd, buf, 256)
    return buf.value


def rect_of(hwnd) -> tuple[int, int, int, int]:
    r = wt.RECT()
    user32.GetWindowRect(hwnd, ctypes.byref(r))
    return (r.left, r.top, r.right, r.bottom)


def windows_of(pid: int) -> list[Win]:
    """进程名下所有的顶层窗口。"""
    found: list[Win] = []

    def visit(hwnd, _):
        owner = wt.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value == pid:
            found.append(Win(hwnd, bool(user32.IsWindowVisible(hwnd)), rect_of(hwnd),
                             _text(user32.GetClassNameW, hwnd), _text(user32.GetWindowTextW, hwnd)))
        return True

    user32.EnumWindows(WNDENUMPROC(visit), 0)
    return found


def client_rect_on_screen(hwnd) -> tuple[int, int, int, int]:
    """窗口客户区（不含标题栏与边框）在屏幕上的位置。"""
    c = wt.RECT()
    user32.GetClientRect(hwnd, ctypes.byref(c))
    origin = wt.POINT(0, 0)
    user32.ClientToScreen(hwnd, ctypes.byref(origin))
    return (origin.x, origin.y, origin.x + c.right, origin.y + c.bottom)


def set_client_size(hwnd, width: int, height: int) -> None:
    """把窗口的客户区调成指定大小（位置不动）。"""
    left, top, right, bottom = rect_of(hwnd)
    cl, ct, cr, cb = client_rect_on_screen(hwnd)
    extra_w = (right - left) - (cr - cl)
    extra_h = (bottom - top) - (cb - ct)
    # SWP_NOZORDER | SWP_NOACTIVATE
    user32.SetWindowPos(hwnd, 0, left, top, width + extra_w, height + extra_h, 0x0004 | 0x0010)


def visible_rect(hwnd) -> tuple[int, int, int, int]:
    """看得见的窗口范围（屏幕坐标）。Windows 10 的有框窗口在 GetWindowRect 里还带着一圈透明的缩放边框，
    框外的东西（桌面、别的窗口）会从那里透出来，截图要把它裁掉。没有这圈边框的窗口两者相同。"""
    r = wt.RECT()
    if dwmapi.DwmGetWindowAttribute(hwnd, 9, ctypes.byref(r), ctypes.sizeof(r)) != 0:  # DWMWA_EXTENDED_FRAME_BOUNDS
        return rect_of(hwnd)
    return (r.left, r.top, r.right, r.bottom)


def set_window_size(hwnd, width: int, height: int) -> None:
    """把窗口看得见的部分（含标题栏）调成指定大小（位置不动）。"""
    left, top, right, bottom = rect_of(hwnd)
    vl, vt, vr, vb = visible_rect(hwnd)
    extra_w, extra_h = (right - left) - (vr - vl), (bottom - top) - (vb - vt)
    user32.SetWindowPos(hwnd, 0, left, top, width + extra_w, height + extra_h, 0x0004 | 0x0010)  # NOZORDER | NOACTIVATE


def client_offset(hwnd) -> tuple[int, int]:
    """客户区左上角相对窗口截图（grab_window，只含看得见的那部分）左上角的偏移（标题栏与可见边框的厚度）。
    窗口截图上量出来的坐标要减掉它才是点击用的客户区坐标。要量的是看得见的部分，不是 GetWindowRect：
    后者在 Windows 10 的有框窗口上还带着一圈透明的缩放边框（左右下各七八个像素），按它量会偏到这么多。"""
    visible_left, visible_top, _vr, _vb = visible_rect(hwnd)
    client_left, client_top, _cr, _cb = client_rect_on_screen(hwnd)
    return (client_left - visible_left, client_top - visible_top)


def work_area() -> tuple[int, int]:
    """主屏的工作区（去掉任务栏）有多大，物理像素（进程是 DPI 感知的）。"""
    r = wt.RECT()
    user32.SystemParametersInfoW(0x0030, 0, ctypes.byref(r), 0)  # SPI_GETWORKAREA
    return (r.right - r.left, r.bottom - r.top)


def force_foreground(hwnd) -> None:
    """把别的进程的窗口提到前台（先挂上当前前台线程的输入队列，否则系统不让）。"""
    fg = user32.GetForegroundWindow()
    fg_tid = user32.GetWindowThreadProcessId(fg, None) if fg else 0
    my_tid = kernel32.GetCurrentThreadId()
    if fg_tid and fg_tid != my_tid:
        user32.AttachThreadInput(my_tid, fg_tid, True)
    user32.ShowWindow(hwnd, 5)  # SW_SHOW
    user32.BringWindowToTop(hwnd)
    user32.SetForegroundWindow(hwnd)
    if fg_tid and fg_tid != my_tid:
        user32.AttachThreadInput(my_tid, fg_tid, False)


def park_cursor(x: int, y: int) -> None:
    user32.SetCursorPos(x, y)


# ---- 键盘：SendInput（要真的改键盘状态，Ctrl 之类的组合键才认） ------------------------------------------------------
class _KeyboardInput(ctypes.Structure):
    _fields_ = [("wVk", wt.WORD), ("wScan", wt.WORD), ("dwFlags", wt.DWORD), ("time", wt.DWORD), ("dwExtraInfo", ctypes.c_size_t)]


class _MouseInput(ctypes.Structure):
    _fields_ = [("dx", wt.LONG), ("dy", wt.LONG), ("mouseData", wt.DWORD), ("dwFlags", wt.DWORD), ("time", wt.DWORD), ("dwExtraInfo", ctypes.c_size_t)]


class _HardwareInput(ctypes.Structure):
    _fields_ = [("uMsg", wt.DWORD), ("wParamL", wt.WORD), ("wParamH", wt.WORD)]


class _InputUnion(ctypes.Union):
    _fields_ = [("mi", _MouseInput), ("ki", _KeyboardInput), ("hi", _HardwareInput)]


class _Input(ctypes.Structure):
    _anonymous_ = ("u",)
    _fields_ = [("type", wt.DWORD), ("u", _InputUnion)]


user32.SendInput.argtypes = [wt.UINT, ctypes.POINTER(_Input), ctypes.c_int]
user32.GetAsyncKeyState.argtypes = [ctypes.c_int]
user32.GetAsyncKeyState.restype = wt.SHORT

VK = {"ctrl": 0x11, "shift": 0x10, "alt": 0x12, "esc": 0x1B, "enter": 0x0D, "tab": 0x09, "space": 0x20, "backspace": 0x08,
      "delete": 0x2E, "left": 0x25, "up": 0x26, "right": 0x27, "down": 0x28, "home": 0x24, "end": 0x23,
      "pageup": 0x21, "pagedown": 0x22, "comma": 0xBC, "period": 0xBE, "minus": 0xBD, "plus": 0xBB, "slash": 0xBF}
for n in range(1, 13):
    VK[f"f{n}"] = 0x6F + n
for c in range(ord("a"), ord("z") + 1):
    VK[chr(c)] = c - 32  # 字母的虚拟键码就是大写字母的码
for c in range(ord("0"), ord("9") + 1):
    VK[chr(c)] = c
EXTENDED = {0x25, 0x26, 0x27, 0x28, 0x24, 0x23, 0x21, 0x22, 0x2E}  # 方向键、Home/End、翻页、Delete 带 E0 前缀
MODIFIERS = {VK[n] for n in ("ctrl", "shift", "alt")}


# 键盘输入的做法（2026-12-09 定）：普通键与文字用 PostMessage 直接发进窗口的消息队列，修饰键（Ctrl、Shift、Alt）
# 用 SendInput 真的按住、拿 GetAsyncKeyState 核对、没按住就重试。为什么弄得这么麻烦：
#   - SendInput 的注入输入走的是系统的输入链，碰上装了许多键盘钩子的机器（KVM、快捷启动器之类）会丢：
#     实测这台 Windows 11 上六个键丢了一个，Ctrl 干脆按不下去；
#   - 改成全用 PostMessage 又不行：winit 的修饰键状态是读真实键盘的（GetAsyncKeyState），
#     post 进去的 Ctrl 不算数，组合键全都认不出来；
#   - 所以普通键 post（钩子管不着、窗口在后台也收得到、输入法也插不上手），
#     修饰键只好仍走注入，但按住之后核对真实状态、不行再来，把“丢了”变成“多试几次”。
# 副作用：注入的修饰键按住的那一小会儿（零点几秒）里，用户敲的键也会带上它，所以组合键之前仍要等用户停手。


_own_tick = 0  # 脚本最后一次发键盘输入的时刻（GetTickCount）；idle_seconds 靠它分清是谁在动键盘


def _send_key(vk: int, up: bool) -> None:
    global _own_tick
    scan = user32.MapVirtualKeyW(vk, 0)
    flags = (0x2 if up else 0) | (0x1 if vk in EXTENDED else 0)
    item = _Input(type=1)
    item.ki = _KeyboardInput(vk, scan, flags, 0, 0)
    if user32.SendInput(1, ctypes.byref(item), ctypes.sizeof(_Input)) != 1:
        raise OSError(f"SendInput 失败（错误 {kernel32.GetLastError()}）")
    _own_tick = kernel32.GetTickCount()


def _mod_down(vk: int) -> bool:
    return (user32.GetAsyncKeyState(vk) & 0x8000) != 0


def hold_modifier(vk: int, down: bool) -> bool:
    """用 SendInput 按住（或松开）一个修饰键，拿真实键盘状态核对，没生效就再试；试了几次都不行才认输。"""
    for _ in range(8):
        _send_key(vk, not down)
        time.sleep(0.07)
        if _mod_down(vk) == down:
            return True
    return False


def post_key(hwnd: int, vk: int, up: bool) -> None:
    """把一个键的按下或松开直接发进窗口的消息队列（不经过系统的输入链）。"""
    scan = user32.MapVirtualKeyW(vk, 0)
    lparam = 1 | (scan << 16)
    if vk in EXTENDED:
        lparam |= 1 << 24
    if up:
        lparam |= 0x3 << 30  # 键之前就是按着的 + 这是一次松开
    user32.PostMessageW(hwnd, 0x0101 if up else 0x0100, vk, lparam)  # WM_KEYUP / WM_KEYDOWN


def post_char(hwnd: int, ch: str) -> None:
    """发一个文字字符（WM_CHAR）：输入框里的文字走的是这条路，不是按键。"""
    user32.PostMessageW(hwnd, 0x0102, ord(ch), 0)


def press_posted(hwnd: int, *names: str, gap: float = 0.05) -> None:
    """按一组键（前面的是修饰键）：修饰键真的按住，其余的键 post 给窗口。"""
    mods = [VK[n] for n in names if VK[n] in MODIFIERS]
    keys = [VK[n] for n in names if VK[n] not in MODIFIERS]
    held = []
    try:
        for mod in mods:
            if not hold_modifier(mod, True):
                raise OSError(f"修饰键 {mod:#x} 按不住")
            held.append(mod)
            time.sleep(gap)
        for vk in keys:
            post_key(hwnd, vk, False)
            time.sleep(gap)
        time.sleep(gap)
        for vk in reversed(keys):
            post_key(hwnd, vk, True)
            time.sleep(gap)
    finally:
        for mod in reversed(held):
            hold_modifier(mod, False)
            time.sleep(gap)


def type_posted(hwnd: int, text: str, gap: float = 0.05) -> None:
    """输入一串文字（只支持小写字母、数字与几个符号）：照真实打字的样子，每个字符按键按下、字符、按键松开。"""
    names = {" ": "space", ".": "period", "-": "minus", ",": "comma"}
    for ch in text:
        if ch in names:
            vk = VK[names[ch]]
        elif ch in VK:
            vk = VK[ch]
        else:
            raise ValueError(f"不知道“{ch}”怎么打")
        post_key(hwnd, vk, False)
        time.sleep(gap)
        post_char(hwnd, ch)
        time.sleep(gap)
        post_key(hwnd, vk, True)
        time.sleep(gap)


# ---- 鼠标：直接给窗口发消息（坐标是客户区的），不动真的指针，用户的鼠标不会被抢 ---------------------------------------
def _lparam(x: int, y: int) -> int:
    return ((y & 0xFFFF) << 16) | (x & 0xFFFF)


def mouse_move(hwnd, x: int, y: int) -> None:
    user32.PostMessageW(hwnd, 0x0200, 0, _lparam(x, y))  # WM_MOUSEMOVE
    time.sleep(0.05)


def mouse_wheel(hwnd, x: int, y: int, notches: int = 1) -> None:
    """滚轮滚几格（正数往上，在 Pikna 里是放大）。WM_MOUSEWHEEL 的坐标是屏幕上的，所以先换算；
    指针的位置程序是从鼠标移动的消息里得知的，所以滚之前要先 mouse_move 到同一处。"""
    client_left, client_top, _cr, _cb = client_rect_on_screen(hwnd)
    wparam = ((120 if notches > 0 else -120) & 0xFFFF) << 16  # 高 16 位是一格的滚动量，低 16 位是按着的修饰键（都没按）
    for _ in range(abs(notches)):
        user32.PostMessageW(hwnd, 0x020A, wparam, _lparam(client_left + x, client_top + y))
        time.sleep(0.12)


def mouse_click(hwnd, x: int, y: int, button: str = "left", double: bool = False) -> None:
    down, up, held = {"left": (0x0201, 0x0202, 0x0001), "right": (0x0204, 0x0205, 0x0002)}[button]
    mouse_move(hwnd, x, y)
    for _ in range(2 if double else 1):
        user32.PostMessageW(hwnd, down, held, _lparam(x, y))
        time.sleep(0.05)
        user32.PostMessageW(hwnd, up, 0, _lparam(x, y))
        time.sleep(0.08)


# ---- 用户有没有在动键盘鼠标 -------------------------------------------------------------------------------------------
class _LastInputInfo(ctypes.Structure):
    _fields_ = [("cbSize", wt.UINT), ("dwTime", wt.DWORD)]


def idle_seconds() -> float:
    """用户有多久没碰键盘鼠标了。SendInput 发的输入系统也记作“最后一次输入”：它若是脚本自己发的，说明那之后用户没动过。"""
    info = _LastInputInfo()
    info.cbSize = ctypes.sizeof(info)
    user32.GetLastInputInfo(ctypes.byref(info))
    if ((_own_tick - info.dwTime) & 0xFFFFFFFF) <= 200:  # 无符号相减：脚本发的输入之后没有别的输入
        return float("inf")
    return ((kernel32.GetTickCount() - info.dwTime) & 0xFFFFFFFF) / 1000.0


# ---- 截图 --------------------------------------------------------------------------------------------------------------
class _BitmapInfoHeader(ctypes.Structure):
    _fields_ = [("biSize", wt.DWORD), ("biWidth", wt.LONG), ("biHeight", wt.LONG), ("biPlanes", wt.WORD), ("biBitCount", wt.WORD),
                ("biCompression", wt.DWORD), ("biSizeImage", wt.DWORD), ("biXPelsPerMeter", wt.LONG), ("biYPelsPerMeter", wt.LONG),
                ("biClrUsed", wt.DWORD), ("biClrImportant", wt.DWORD)]


def _to_image(mem, bmp, w: int, h: int) -> Image.Image:
    header = _BitmapInfoHeader(ctypes.sizeof(_BitmapInfoHeader), w, -h, 1, 32, 0, 0, 0, 0, 0, 0)
    buf = ctypes.create_string_buffer(w * h * 4)
    gdi32.GetDIBits(mem, bmp, 0, h, buf, ctypes.byref(header), 0)
    return Image.frombuffer("RGBA", (w, h), buf.raw, "raw", "BGRA", 0, 1).convert("RGB")


def grab_window(hwnd) -> Image.Image:
    """PrintWindow：窗口被别的盖住也截得到它自己（含标题栏），只看得见的那部分。"""
    left, top, right, bottom = rect_of(hwnd)
    vl, vt, vr, vb = visible_rect(hwnd)
    return _print_window(hwnd).crop((vl - left, vt - top, vr - left, vb - top))


def _print_window(hwnd) -> Image.Image:
    left, top, right, bottom = rect_of(hwnd)
    w, h = right - left, bottom - top
    dc = user32.GetWindowDC(hwnd)
    mem = gdi32.CreateCompatibleDC(dc)
    bmp = gdi32.CreateCompatibleBitmap(dc, w, h)
    gdi32.SelectObject(mem, bmp)
    user32.PrintWindow(hwnd, mem, 2)  # PW_RENDERFULLCONTENT
    image = _to_image(mem, bmp, w, h)
    gdi32.DeleteObject(bmp)
    gdi32.DeleteDC(mem)
    user32.ReleaseDC(hwnd, dc)
    return image
