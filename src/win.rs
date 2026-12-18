//! Windows side: input hooks, injection, tray icon and the command line.
use crate::{clip, config, ui, core::{Act, Core, Key, Pt, Rect}, net::{self, Node}};
use std::{
    env, fs, io::Write, mem::{size_of, zeroed}, os::windows::process::CommandExt, path::PathBuf, process::{Command, exit},
    ptr::{null, null_mut}, sync::{Arc, Mutex, OnceLock, atomic::{AtomicI32, AtomicIsize, Ordering::Relaxed}}, time::Instant,
};
use windows_sys::{
    Win32::{
        Foundation::*, Graphics::Gdi::*, System::{Console::*, LibraryLoader::GetModuleHandleW, Threading::*},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::{BOOL, PCWSTR, w},
};

static NODE: OnceLock<Arc<Node>> = OnceLock::new();
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static COVER: AtomicIsize = AtomicIsize::new(0);
static LOG: OnceLock<Mutex<fs::File>> = OnceLock::new();
/// Where we last warped the cursor, so the hook does not take the warp for a hand movement.
static WARP: (AtomicI32, AtomicI32) = (AtomicI32::new(i32::MIN), AtomicI32::new(i32::MIN));

const WM_PARK: u32 = WM_APP;
const WM_UNPARK: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
const NO_WINDOW: u32 = 0x0800_0000;

pub fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

pub fn log(m: &str) {
    if let Some(f) = LOG.get() {
        let mut t = unsafe { zeroed() };
        unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
        let _ = writeln!(f.lock().unwrap_or_else(|e| e.into_inner()), "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {m}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    }
}

// ---------------------------------------------------------------- command line

const HELP: &str = "zero-board: um mouse e um teclado para vários PCs com Windows.\n\n\
    zero-board init IP1 IP2 ...   cria o zero-board.conf (IPs da esquerda para a direita;\n                             o primeiro é o principal)\n\
    zero-board install            instala para iniciar com o Windows (pede administrador)\n\
    zero-board uninstall          remove\n\
    zero-board run                roda sem instalar\n\n\
    No PC principal, Ctrl+Alt+F1, F2...: vai direto para o PC 1, 2...\n\
    Ctrl+Alt+F12: liga/desliga a passagem pela borda da tela.";

fn say(m: &str) {
    if unsafe { GetConsoleWindow() }.is_null() {
        unsafe { MessageBoxW(null_mut(), wide(m).as_ptr(), w!("zero-board"), MB_OK) };
    } else {
        println!("\n{m}");
    }
}

fn die(m: &str) -> ! { log(m); say(m); exit(1) }

fn home() -> PathBuf { env::current_exe().unwrap_or_default().parent().map(Into::into).unwrap_or_default() }

pub fn conf_path() -> PathBuf { home().join("zero-board.conf") }

fn load() -> Result<config::Config, String> {
    let text = fs::read_to_string(conf_path()).map_err(|_| "Ainda não configurado.".to_string())?;
    let forced = env::var("ZB_NAME").ok();
    config::parse(&text, forced.as_deref(), config::route)
}

/// Starts a fresh copy (it waits for this one to quit) and quits.
pub fn restart() -> ! {
    let _ = Command::new(env::current_exe().unwrap_or_default()).arg("run").env("ZB_RESTART", "1").spawn();
    exit(0)
}

pub fn main() {
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("init") if args.len() > 2 => {
            let p = home().join("zero-board.conf");
            let t = config::template(&args[1..]).unwrap_or_else(|e| die(&e));
            let r = fs::OpenOptions::new().write(true).create_new(true).open(&p)
                .and_then(|mut f| f.write_all(t.replace('\n', "\r\n").as_bytes()));
            match r {
                Ok(()) => say(&format!("Criado: {}\nCopie o zero-board.exe e este arquivo para os outros PCs e rode 'zero-board install' em cada um.", p.display())),
                Err(e) => die(&format!("{}: {e}", p.display())),
            }
        }
        Some("install") => {
            let c = load().unwrap_or_else(|e| die(&e));
            // Only the master listens, so only it needs a firewall rule.
            let port = if c.me == c.master { c.addrs[c.me].rsplit_once(':').unwrap().1.to_string() } else { String::new() };
            let peers: Vec<_> = c.addrs.iter().enumerate().filter(|p| p.0 != c.me).map(|p| p.1.rsplit_once(':').unwrap().0).collect();
            admin(INSTALL, &port, &peers.join(","), "Instalado e rodando. O ícone fica na bandeja, perto do relógio.");
        }
        Some("uninstall") => admin(UNINSTALL, "", "", "Removido."),
        None | Some("run") => run(),
        _ => say(HELP),
    }
}

// Elevated so that it also works over elevated windows; hence the copy in Program Files, where
// only administrators can swap the exe. The defaults of a scheduled task would stop it on
// battery, kill it after 3 days and run it at low priority.
const INSTALL: &str = r#"
$ErrorActionPreference = 'Stop'
$dst = "$env:ProgramFiles\zero-board"
Stop-ScheduledTask -TaskName zero-board -ErrorAction SilentlyContinue
Get-Process zero-board -ErrorAction SilentlyContinue | Where-Object Id -ne $env:ZB_PID | Stop-Process -Force
Start-Sleep 1
$user = (Get-CimInstance Win32_ComputerSystem).UserName
if (-not $user) { $user = "$env:USERDOMAIN\$env:USERNAME" }
if ($env:ZB_HOME -ne $dst) {
  New-Item -ItemType Directory -Force $dst | Out-Null
  Copy-Item "$env:ZB_HOME\zero-board.conf" $dst -Force
  Copy-Item $env:ZB_EXE "$dst\zero-board.exe" -Force
}
icacls "$dst\zero-board.conf" /inheritance:r /grant:r '*S-1-5-32-544:F' '*S-1-5-18:F' "${user}:R" | Out-Null
if ($LASTEXITCODE) { throw 'icacls falhou' }
Remove-NetFirewallRule -DisplayName zero-board -ErrorAction SilentlyContinue
if ($env:ZB_PORT) { New-NetFirewallRule -DisplayName zero-board -Direction Inbound -Action Allow -Protocol TCP -LocalPort $env:ZB_PORT -Program "$dst\zero-board.exe" -RemoteAddress ($env:ZB_PEERS -split ',') -Profile Any | Out-Null }
$set = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit 0 -Priority 4 -RestartCount 999 -RestartInterval (New-TimeSpan -Minutes 1) -MultipleInstances IgnoreNew
Register-ScheduledTask -TaskName zero-board -Force -Action (New-ScheduledTaskAction -Execute "$dst\zero-board.exe" -Argument run) -Trigger (New-ScheduledTaskTrigger -AtLogOn -User $user) -Principal (New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest) -Settings $set | Out-Null
Start-ScheduledTask -TaskName zero-board
"#;

const UNINSTALL: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
Stop-ScheduledTask -TaskName zero-board
Unregister-ScheduledTask -TaskName zero-board -Confirm:$false
Remove-NetFirewallRule -DisplayName zero-board
Get-Process zero-board | Where-Object Id -ne $env:ZB_PID | Stop-Process -Force
Start-Sleep 1
Remove-Item "$env:ProgramFiles\zero-board" -Recurse -Force
exit 0
"#;

fn admin(script: &str, port: &str, peers: &str, done: &str) {
    let exe = env::current_exe().unwrap_or_default();
    if unsafe { IsUserAnAdmin() } == 0 {
        let verb = env::args().nth(1).unwrap_or_default();
        let r = unsafe { ShellExecuteW(null_mut(), w!("runas"), wide(&exe.to_string_lossy()).as_ptr(), wide(&verb).as_ptr(), null(), SW_SHOWNORMAL) };
        if r as isize <= 32 { die("Precisa da permissão de administrador.") }
        return;
    }
    let out = Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", script]).creation_flags(NO_WINDOW)
        .env("ZB_HOME", home()).env("ZB_EXE", &exe).env("ZB_PORT", port).env("ZB_PEERS", peers).env("ZB_PID", std::process::id().to_string()).output();
    match out {
        Ok(o) if o.status.success() => say(done),
        Ok(o) => die(&String::from_utf8_lossy(&o.stderr)),
        Err(e) => die(&format!("powershell: {e}")),
    }
}

// ---------------------------------------------------------------- running

fn run() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let restarting = env::var_os("ZB_RESTART").is_some();
        for tries in 0.. {
            let m = CreateMutexW(null(), 0, wide("zero-board").as_ptr());
            if GetLastError() != ERROR_ALREADY_EXISTS { break }
            CloseHandle(m);
            if !restarting || tries == 50 { die("O zero-board já está rodando: o ícone fica perto do relógio.") }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    // Not configured yet, or the file is wrong: the settings window says why and fixes it.
    let c = load().unwrap_or_else(|problem| { ui::show(None, problem); exit(0) });
    unsafe {
        SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS);
        // Windows 11 slows down processes without a visible window; ask it not to.
        let full_speed = PROCESS_POWER_THROTTLING_STATE { Version: 1, ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED, StateMask: 0 };
        SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, &full_speed as *const _ as _, size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32);
    }
    if let Ok(f) = fs::File::create(env::temp_dir().join(format!("zero-board-{}.log", c.names[c.me].replace(':', "_")))) { let _ = LOG.set(Mutex::new(f)); }
    std::panic::set_hook(Box::new(|p| log(&format!("ERRO: {p}"))));
    log(&format!("zero-board {} em {}", env!("CARGO_PKG_VERSION"), c.names[c.me]));

    let mut core = Core::new(c.names, c.me);
    core.master = c.master;
    core.awake = c.awake;
    core.screens = screens();
    let node = Arc::new(Node {
        core: Mutex::new(core), key: c.key, addrs: c.addrs,
        cursor: Box::new(cursor), apply: Box::new(apply), clip: Box::new(clip::receive), log: Box::new(log),
    });
    let _ = NODE.set(node.clone());
    windows();
    clip::start(node.clone());
    net::start(node);

    // This thread only pumps hooks: Windows silently removes a hook whose thread is slow.
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let mut hooks = [null_mut(); 2];
        hook(&mut hooks);
        if hooks.iter().any(|h| h.is_null()) { die("Não consegui capturar o mouse e o teclado.") }
        SetTimer(WINDOW.load(Relaxed) as HWND, 1, 5000, None);
        tray(NIM_ADD);
        let mut m: MSG = zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            if m.message == WM_TIMER {
                // Cheap insurance: if a hook was removed behind our back, it is back within 5 s.
                hook(&mut hooks);
                refresh_screens();
                if tray(NIM_MODIFY) == 0 { tray(NIM_ADD); }
            }
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        tray(NIM_DELETE);
    }
    exit(0)
}

unsafe fn hook(h: &mut [HHOOK; 2]) {
    unsafe {
        let module = GetModuleHandleW(null());
        for (slot, new) in h.iter_mut().zip([SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), module, 0), SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), module, 0)]) {
            if !new.is_null() {
                let old = std::mem::replace(slot, new);
                if !old.is_null() { UnhookWindowsHookEx(old); }
            }
        }
    }
}

/// Injected input is ignored: it is ours, or another program's. The Wine test build does the
/// opposite, and listens only to the events that the test marks.
fn by_hand(injected: bool, extra: usize) -> bool {
    if cfg!(feature = "wine-test") { extra == 0x7E57 } else { !injected }
}

unsafe extern "system" fn on_mouse(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let m = unsafe { &*(lp as *const MSLLHOOKSTRUCT) };
        let warp = wp as u32 == WM_MOUSEMOVE && (m.pt.x, m.pt.y) == (WARP.0.load(Relaxed), WARP.1.load(Relaxed));
        if by_hand(m.flags & LLMHF_INJECTED != 0, m.dwExtraInfo) && !warp {
            let hi = (m.mouseData >> 16) as u16;
            let button = |vk, down| NODE.get().unwrap().core().key(Key { vk, scan: 0, ext: false, down }, Instant::now());
            let x = if hi == XBUTTON1 { VK_XBUTTON1 } else { VK_XBUTTON2 };
            let (swallow, acts) = match wp as u32 {
                WM_MOUSEMOVE => { let at = cursor(); NODE.get().unwrap().core().mouse((m.pt.x, m.pt.y), at) }
                WM_LBUTTONDOWN => button(VK_LBUTTON, true),
                WM_LBUTTONUP => button(VK_LBUTTON, false),
                WM_RBUTTONDOWN => button(VK_RBUTTON, true),
                WM_RBUTTONUP => button(VK_RBUTTON, false),
                WM_MBUTTONDOWN => button(VK_MBUTTON, true),
                WM_MBUTTONUP => button(VK_MBUTTON, false),
                WM_XBUTTONDOWN => button(x, true),
                WM_XBUTTONUP => button(x, false),
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL => (NODE.get().unwrap().core().wheel(wp as u32 == WM_MOUSEHWHEEL, hi as i16 as i32), vec![]),
                _ => (false, vec![]),
            };
            apply(acts);
            if swallow { return 1 }
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wp, lp) }
}

unsafe extern "system" fn on_key(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = unsafe { &*(lp as *const KBDLLHOOKSTRUCT) };
        if by_hand(k.flags & LLKHF_INJECTED != 0, k.dwExtraInfo) {
            let key = Key { vk: k.vkCode as u16, scan: k.scanCode as u16, ext: k.flags & LLKHF_EXTENDED != 0, down: k.flags & LLKHF_UP == 0 };
            let (swallow, acts) = NODE.get().unwrap().core().key(key, Instant::now());
            apply(acts);
            if swallow { return 1 }
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wp, lp) }
}

/// Called without the core lock: SendInput waits for our own hooks.
fn apply(acts: Vec<Act>) {
    for a in acts {
        let w = WINDOW.load(Relaxed) as HWND;
        match a {
            Act::Park => unsafe { PostMessageW(w, WM_PARK, 0, 0); },
            // Warp right now: the first move may arrive before the window thread wakes up.
            Act::Cursor(p) => { warp(p); unsafe { PostMessageW(w, WM_UNPARK, 0, 0) }; }
            Act::MoveTo(p) => {
                let b = NODE.get().unwrap().core().bounds();
                // Rounded up, because Windows rounds down when converting back to pixels.
                let n = |v: i32, lo: i32, hi: i32| (((v - lo) as i64 * 65536 + (hi - lo - 1) as i64) / (hi - lo).max(1) as i64) as i32;
                send_mouse(n(p.0, b.l, b.r), n(p.1, b.t, b.b), 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK);
            }
            Act::Wheel { horizontal, delta } => send_mouse(0, 0, delta, if horizontal { MOUSEEVENTF_HWHEEL } else { MOUSEEVENTF_WHEEL }),
            // One pixel there and back: input for Windows' idle timer, nothing for the user.
            Act::Poke => { send_mouse(1, 0, 0, MOUSEEVENTF_MOVE); send_mouse(-1, 0, 0, MOUSEEVENTF_MOVE); }
            Act::Key(k) => {
                let pick = |down, up| if k.down { down } else { up };
                match k.vk {
                    VK_LBUTTON => send_mouse(0, 0, 0, pick(MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP)),
                    VK_RBUTTON => send_mouse(0, 0, 0, pick(MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP)),
                    VK_MBUTTON => send_mouse(0, 0, 0, pick(MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP)),
                    VK_XBUTTON1 | VK_XBUTTON2 => send_mouse(0, 0, (k.vk - VK_XBUTTON1 + 1) as i32, pick(MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP)),
                    _ => send(INPUT_KEYBOARD, INPUT_0 { ki: KEYBDINPUT {
                        wVk: k.vk, wScan: k.scan, time: 0, dwExtraInfo: 0,
                        dwFlags: if k.ext { KEYEVENTF_EXTENDEDKEY } else { 0 } | pick(0, KEYEVENTF_KEYUP),
                    } }),
                }
            }
        }
    }
}

fn send_mouse(dx: i32, dy: i32, data: i32, flags: u32) {
    send(INPUT_MOUSE, INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 } })
}

fn send(kind: u32, data: INPUT_0) {
    let i = windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT { r#type: kind, Anonymous: data };
    unsafe { SendInput(1, &i, size_of_val(&i) as i32) };
}

fn cursor() -> Pt {
    let mut p = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

fn warp((x, y): Pt) {
    WARP.0.store(x, Relaxed);
    WARP.1.store(y, Relaxed);
    unsafe { SetCursorPos(x, y) };
}

fn screens() -> Vec<Rect> {
    unsafe extern "system" fn add(_: HMONITOR, _: HDC, r: *mut RECT, v: LPARAM) -> BOOL {
        let (r, v) = unsafe { (&*r, &mut *(v as *mut Vec<Rect>)) };
        v.push(Rect { l: r.left, t: r.top, r: r.right, b: r.bottom });
        1
    }
    let mut v = vec![];
    unsafe { EnumDisplayMonitors(null_mut(), null(), Some(add), &mut v as *mut _ as LPARAM) };
    v
}

fn refresh_screens() {
    let s = screens();
    if !s.is_empty() { NODE.get().unwrap().core().screens = s }
}

// ---------------------------------------------------------------- windows

fn windows() {
    unsafe {
        let module = GetModuleHandleW(null());
        let class = |name, proc| { let mut c: WNDCLASSW = zeroed(); c.lpfnWndProc = proc; c.hInstance = module; c.lpszClassName = name; RegisterClassW(&c); };
        class(w!("zero-board"), Some(on_window as _));
        class(w!("zero-board-cover"), Some(on_cover as _));
        let create = |ex, name, size| CreateWindowExW(ex, name, name, WS_POPUP, 0, 0, size, size, null_mut(), null_mut(), module, null());
        WINDOW.store(create(WS_EX_TOOLWINDOW, w!("zero-board"), 0) as isize, Relaxed);
        let cover = create(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED, w!("zero-board-cover"), 64);
        SetLayeredWindowAttributes(cover, 0, 1, LWA_ALPHA);
        COVER.store(cover as isize, Relaxed);
    }
}

/// A nearly invisible window under the parked cursor whose only job is to show no cursor.
unsafe extern "system" fn on_cover(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_SETCURSOR { unsafe { SetCursor(null_mut()) }; return 1 }
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

unsafe extern "system" fn on_window(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let cover = COVER.load(Relaxed) as HWND;
    unsafe {
        match m {
            WM_PARK if NODE.get().unwrap().core().away() => {
                let (x, y) = (GetSystemMetrics(SM_CXSCREEN) / 2, GetSystemMetrics(SM_CYSCREEN) / 2);
                SetWindowPos(cover, HWND_TOPMOST, x - 32, y - 32, 64, 64, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                warp((x, y));
            }
            WM_UNPARK => { ShowWindow(cover, SW_HIDE); }
            WM_DISPLAYCHANGE => refresh_screens(),
            WM_TRAY if lp as u32 == WM_RBUTTONUP || lp as u32 == WM_LBUTTONUP => {
                let menu = CreatePopupMenu();
                for l in NODE.get().unwrap().core().status().1.lines() { AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, wide(l).as_ptr()); }
                AppendMenuW(menu, MF_SEPARATOR, 0, null());
                AppendMenuW(menu, MF_STRING, 2, w!("Configurações..."));
                AppendMenuW(menu, MF_STRING, 1, w!("Sair"));
                SetForegroundWindow(h);
                let (x, y) = cursor();
                let pick = if lp as u32 == WM_LBUTTONUP { 2 } else { TrackPopupMenu(menu, TPM_RETURNCMD, x, y, 0, h, null()) };
                match pick {
                    1 => PostQuitMessage(0),
                    2 => { let n = NODE.get().unwrap().clone(); std::thread::spawn(move || ui::show(Some(n), String::new())); }
                    _ => {}
                }
                DestroyMenu(menu);
            }
            _ => return DefWindowProcW(h, m, wp, lp),
        }
        0
    }
}

fn tray(op: u32) -> BOOL {
    let (ok, status) = NODE.get().unwrap().core().status();
    unsafe {
        let mut d: NOTIFYICONDATAW = zeroed();
        d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = WINDOW.load(Relaxed) as HWND;
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        d.uCallbackMessage = WM_TRAY;
        // The zero-board icon (app.rc) at tray size; shared, so the refresh every 5 s loads nothing new.
        let small = |m| LoadImageW(m, 1 as PCWSTR, IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_SHARED);
        d.hIcon = if ok { small(GetModuleHandleW(null())) as HICON } else { LoadIconW(null_mut(), IDI_WARNING) };
        for (to, c) in d.szTip[..127].iter_mut().zip(format!("zero-board\n{status}").encode_utf16()) { *to = c }
        Shell_NotifyIconW(op, &d)
    }
}

