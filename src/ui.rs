//! Settings window: the PCs, the master and the key. Saving writes zero-board.conf and restarts.
//! The PCs are a row of boxes painted on the window itself; dragging a box changes its position.
use crate::{clip, config, layout, net::Node, win::{self, wide}};
use std::{
    env, fs, mem::{size_of, zeroed}, os::windows::process::CommandExt, process::Command, ptr::{null, null_mut},
    sync::{Arc, Mutex, atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicUsize, Ordering::Relaxed}},
};
use windows_sys::{
    Win32::{
        Foundation::*, Graphics::Gdi::*, System::{DataExchange::*, LibraryLoader::GetModuleHandleW},
        UI::{HiDpi::*, Input::KeyboardAndMouse::{EnableWindow, GetFocus, ReleaseCapture, SetCapture, SetFocus}, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};

const NEW_IP: i32 = 2;
const MASTER: i32 = 4;
const KEY: i32 = 6;
const NEW_KEY: i32 = 7;
const COPY_KEY: i32 = 8;
const EDGES: i32 = 9;
const STARTUP: i32 = 10;
const STATUS: i32 = 11;
const SAVE: i32 = 12;
const ADD: i32 = 13;
const LEFT: i32 = 14;
const RIGHT: i32 = 15;
const REMOVE: i32 = 16;
const AWAKE: i32 = 17;

/// Where the row of boxes is in the window, in pixels at 96 dpi.
const ROW_X: i32 = 12;
const ROW_Y: i32 = 34;
const ROW_W: i32 = 456;

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static NODE: Mutex<Option<Arc<Node>>> = Mutex::new(None);
static PROBLEM: Mutex<String> = Mutex::new(String::new());
/// The PCs from left to right, the IP of this one, and the box that is selected or being dragged.
static PCS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static ME: Mutex<String> = Mutex::new(String::new());
static SEL: AtomicUsize = AtomicUsize::new(0);
static DRAG: AtomicBool = AtomicBool::new(false);
static DPI: AtomicU32 = AtomicU32::new(96);
static FONT: AtomicIsize = AtomicIsize::new(0);

/// Opens the window, or brings it forward if it is open. Returns when it is closed.
pub fn show(node: Option<Arc<Node>>, problem: String) {
    let open = WINDOW.load(Relaxed) as HWND;
    if !open.is_null() { unsafe { ShowWindow(open, SW_RESTORE); SetForegroundWindow(open); } return }
    *NODE.lock().unwrap() = node;
    *PROBLEM.lock().unwrap() = problem;
    unsafe {
        let module = GetModuleHandleW(null());
        let mut c: WNDCLASSW = zeroed();
        c.lpfnWndProc = Some(on_window);
        c.hInstance = module;
        c.lpszClassName = w!("zero-board-settings");
        c.hbrBackground = (COLOR_BTNFACE + 1) as usize as HBRUSH;
        c.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        c.hIcon = LoadIconW(module, 1 as PCWSTR); // the zero-board icon, from app.rc
        RegisterClassW(&c);
        let dpi = GetDpiForSystem();
        let px = |v: i32| v * dpi as i32 / 96;
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut r = RECT { left: 0, top: 0, right: px(480), bottom: px(528) };
        AdjustWindowRectExForDpi(&mut r, style, 0, 0, dpi);
        let (w_, h_) = (r.right - r.left, r.bottom - r.top);
        let (x, y) = ((GetSystemMetrics(SM_CXSCREEN) - w_) / 2, (GetSystemMetrics(SM_CYSCREEN) - h_) / 2);
        let h = CreateWindowExW(0, c.lpszClassName, w!("zero-board"), style, x, y, w_, h_, null_mut(), null_mut(), module, null());
        WINDOW.store(h as isize, Relaxed);
        build(h, dpi);
        ShowWindow(h, SW_SHOW);
        SetForegroundWindow(h);
        let mut m: MSG = zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            // Tab and Enter move between the fields, as in any Windows dialog.
            if IsDialogMessageW(h, &m) == 0 { TranslateMessage(&m); DispatchMessageW(&m); }
        }
        WINDOW.store(0, Relaxed);
    }
}

unsafe fn build(h: HWND, dpi: u32) {
    unsafe {
        let px = |v: i32| v * dpi as i32 / 96;
        let mut ncm: NONCLIENTMETRICSW = zeroed();
        ncm.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
        SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, ncm.cbSize, &mut ncm as *mut _ as _, 0, dpi);
        let font = CreateFontIndirectW(&ncm.lfMessageFont);
        let add = |class: PCWSTR, text: &str, style: u32, id: i32, x: i32, y: i32, w_: i32, h_: i32| {
            let c = CreateWindowExW(if class == w!("EDIT") { WS_EX_CLIENTEDGE } else { 0 }, class, wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | style, px(x), px(y), px(w_), px(h_), h, id as usize as HMENU, null_mut(), null());
            SendMessageW(c, WM_SETFONT, font as usize, 1);
            c
        };
        let label = |text: &str, y: i32| add(w!("STATIC"), text, 0, 0, 12, y, 456, 18);
        let text = fs::read_to_string(win::conf_path()).unwrap_or_default();
        let [key, layout, master, awake] = config::fields(&text);
        let me = config::my_ip().unwrap_or_default();
        *PCS.lock().unwrap() = layout.unwrap_or(me.clone()).split_whitespace().map(String::from).collect();
        *ME.lock().unwrap() = me.clone();
        SEL.store(0, Relaxed);
        DRAG.store(false, Relaxed);
        DPI.store(dpi, Relaxed);
        FONT.store(font as isize, Relaxed);

        label("PCs: arraste cada caixa para a posição do PC, da esquerda para a direita", 12);
        // The row of boxes is painted between here and the next line of controls.
        add(w!("EDIT"), "", WS_TABSTOP | ES_AUTOHSCROLL as u32, NEW_IP, 12, 98, 150, 24);
        add(w!("BUTTON"), "Adicionar IP", WS_TABSTOP, ADD, 168, 97, 90, 26);
        add(w!("BUTTON"), "◀", WS_TABSTOP, LEFT, 270, 97, 36, 26);
        add(w!("BUTTON"), "▶", WS_TABSTOP, RIGHT, 310, 97, 36, 26);
        add(w!("BUTTON"), "Remover", WS_TABSTOP, REMOVE, 358, 97, 84, 26);
        label(&format!("O IP deste PC é {}. A lista é a mesma em todos os PCs.", if me.is_empty() { "?" } else { &me }), 130);
        label("PC principal (o que tem o mouse e o teclado)", 160);
        add(w!("COMBOBOX"), "", WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32, MASTER, 12, 180, 220, 200);
        label("Chave: a mesma em todos os PCs. Trate como senha.", 214);
        add(w!("EDIT"), &key.unwrap_or_else(config::new_key), WS_TABSTOP | ES_PASSWORD as u32 | ES_AUTOHSCROLL as u32, KEY, 12, 234, 456, 24);
        add(w!("BUTTON"), "Copiar chave", WS_TABSTOP, COPY_KEY, 12, 266, 120, 26);
        add(w!("BUTTON"), "Nova chave", WS_TABSTOP, NEW_KEY, 140, 266, 120, 26);
        let edges = add(w!("BUTTON"), "Passar o cursor pela borda da tela (Ctrl+Alt+F12)", WS_TABSTOP | BS_AUTOCHECKBOX as u32, EDGES, 12, 306, 456, 22);
        // Saved in the file like the PCs and the key, so it only changes with "Salvar e reiniciar".
        let keep_awake = add(w!("BUTTON"), "Não deixar o protetor de tela começar nos outros PCs", WS_TABSTOP | BS_AUTOCHECKBOX as u32, AWAKE, 12, 332, 456, 22);
        let startup = add(w!("BUTTON"), "Iniciar com o Windows (pede administrador)", WS_TABSTOP | BS_AUTOCHECKBOX as u32, STARTUP, 12, 358, 456, 22);
        add(w!("STATIC"), "", 0x10 /* SS_ETCHEDHORZ */, 0, 12, 390, 456, 2);
        add(w!("STATIC"), "", 0, STATUS, 12, 400, 456, 76);
        add(w!("BUTTON"), "Salvar e reiniciar", WS_TABSTOP | BS_DEFPUSHBUTTON as u32, SAVE, 318, 490, 150, 28);

        fill_master(h, master.as_deref());
        let node = NODE.lock().unwrap().clone();
        let check = |c: HWND, on: bool| { SendMessageW(c, BM_SETCHECK, on as usize, 0); };
        check(edges, node.as_ref().is_none_or(|n| n.core().edges));
        check(keep_awake, awake.is_some_and(|a| a.eq_ignore_ascii_case("on")));
        if node.is_none() { EnableWindow(edges, 0); EnableWindow(startup, 0); }
        let installed = Command::new("schtasks").args(["/query", "/tn", "zero-board"]).creation_flags(0x0800_0000)
            .output().is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("zero-board"));
        check(startup, installed);
        refresh(h);
        SetTimer(h, 1, 1000, None);
        SetFocus(GetDlgItem(h, NEW_IP));
    }
}

fn get(h: HWND, id: i32) -> String {
    unsafe {
        let c = GetDlgItem(h, id);
        let mut b = vec![0u16; GetWindowTextLengthW(c) as usize + 1];
        GetWindowTextW(c, b.as_mut_ptr(), b.len() as i32);
        String::from_utf16_lossy(&b[..b.len() - 1]).trim().to_string()
    }
}

fn ips() -> Vec<String> { PCS.lock().unwrap().clone() }

fn px(v: i32) -> i32 { v * DPI.load(Relaxed) as i32 / 96 }

/// Mouse position of a message, in pixels at 96 dpi from the row's top left corner.
fn in_row(lp: LPARAM) -> (i32, i32) {
    let at = |v: isize| (v & 0xffff) as u16 as i16 as i32 * 96 / DPI.load(Relaxed) as i32;
    (at(lp) - ROW_X, at(lp >> 16) - ROW_Y)
}

/// After the PCs changed: the master list follows them and the row is painted again.
fn changed(h: HWND) {
    fill_master(h, None);
    redraw(h);
}

fn redraw(h: HWND) {
    let r = RECT { left: px(ROW_X), top: px(ROW_Y), right: px(ROW_X + ROW_W), bottom: px(ROW_Y + layout::H) };
    unsafe { InvalidateRect(h, &r, 1) };
}

/// One box per PC: its IP and, below it, whether it is this PC or the master.
unsafe fn paint(h: HWND) {
    unsafe {
        let mut ps: PAINTSTRUCT = zeroed();
        let dc = BeginPaint(h, &mut ps);
        let old = SelectObject(dc, FONT.load(Relaxed) as HGDIOBJ);
        SetBkMode(dc, 1 /* TRANSPARENT */);
        SetTextColor(dc, GetSysColor(COLOR_WINDOWTEXT));
        let (pcs, me, master, sel) = (ips(), ME.lock().unwrap().clone(), get(h, MASTER), SEL.load(Relaxed));
        let w_ = layout::width(pcs.len(), ROW_W);
        for (i, ip) in pcs.iter().enumerate() {
            let x = ROW_X + layout::left(i, pcs.len(), ROW_W);
            let mut r = RECT { left: px(x), top: px(ROW_Y), right: px(x + w_), bottom: px(ROW_Y + layout::H) };
            FillRect(dc, &r, GetSysColorBrush(COLOR_WINDOW));
            FrameRect(dc, &r, GetSysColorBrush(if i == sel { COLOR_HIGHLIGHT } else { COLOR_WINDOWFRAME }));
            if i == sel {
                let inner = RECT { left: r.left + 1, top: r.top + 1, right: r.right - 1, bottom: r.bottom - 1 };
                FrameRect(dc, &inner, GetSysColorBrush(COLOR_HIGHLIGHT));
            }
            let mine = config::addr(ip).zip(config::addr(&me)).is_some_and(|(a, b)| a.ip() == b.ip());
            let role = match (mine, *ip == master) {
                (true, true) => "este PC, principal",
                (true, false) => "este PC",
                (false, true) => "principal",
                (false, false) => "",
            };
            let text = wide(&format!("{ip}\n{role}"));
            r.top += px(10);
            DrawTextW(dc, text.as_ptr(), -1, &mut r, DT_CENTER | DT_NOPREFIX | DT_WORDBREAK);
        }
        SelectObject(dc, old);
        EndPaint(h, &ps);
    }
}

/// Adds the IP typed in the box below the row, as the last PC on the right.
fn add_pc(h: HWND) {
    let ip = get(h, NEW_IP);
    if config::addr(&ip).is_none() { return say(h, &format!("'{ip}' não é um IP (ex.: 192.168.0.10)")) }
    if ips().iter().any(|p| config::addr(p) == config::addr(&ip)) { return say(h, "Esse IP já está na lista.") }
    let at = { let mut pcs = PCS.lock().unwrap(); pcs.push(ip); pcs.len() - 1 };
    SEL.store(at, Relaxed);
    unsafe { SetWindowTextW(GetDlgItem(h, NEW_IP), w!("")) };
    changed(h);
}

/// Moves the selected box to position `to`; the selection follows it.
fn move_to(h: HWND, to: usize) {
    let from = SEL.load(Relaxed);
    let n = { let mut pcs = PCS.lock().unwrap(); layout::mv(&mut pcs, from, to); pcs.len() };
    if from != to && from < n && to < n {
        SEL.store(to, Relaxed);
        changed(h);
    }
}

fn remove_pc(h: HWND) {
    let at = SEL.load(Relaxed);
    let n = { let mut pcs = PCS.lock().unwrap(); if at < pcs.len() { pcs.remove(at); } pcs.len() };
    SEL.store(at.min(n.saturating_sub(1)), Relaxed);
    changed(h);
}

/// The master list follows the IP list; the choice is kept while it is still in it.
fn fill_master(h: HWND, keep: Option<&str>) {
    unsafe {
        let combo = GetDlgItem(h, MASTER);
        let keep = keep.map(String::from).unwrap_or_else(|| get(h, MASTER));
        SendMessageW(combo, CB_RESETCONTENT, 0, 0);
        let list = ips();
        for ip in &list { SendMessageW(combo, CB_ADDSTRING, 0, wide(ip).as_ptr() as isize); }
        let at = list.iter().position(|i| *i == keep).unwrap_or(0);
        SendMessageW(combo, CB_SETCURSEL, at, 0);
    }
}

fn refresh(h: HWND) {
    let text = match NODE.lock().unwrap().as_ref() {
        Some(n) => { let (ok, s) = n.core().status(); format!("{}\n{s}", if ok { "Tudo conectado." } else { "Esperando conexão:" }) }
        None => format!("Não está rodando: {}\nPreencha e clique em Salvar.", PROBLEM.lock().unwrap()),
    };
    unsafe { SetWindowTextW(GetDlgItem(h, STATUS), wide(&text).as_ptr()) };
}

fn say(h: HWND, m: &str) { unsafe { MessageBoxW(h, wide(m).as_ptr(), w!("zero-board"), MB_OK | MB_ICONWARNING) }; }

fn save(h: HWND) {
    let (list, key, master) = (ips(), get(h, KEY), get(h, MASTER));
    if list.len() < 2 { return say(h, "Ponha o IP de pelo menos dois PCs.") }
    let awake = unsafe { SendMessageW(GetDlgItem(h, AWAKE), BM_GETCHECK, 0, 0) } == 1;
    let text = config::text(&key, &list, &master, awake);
    let forced = env::var("ZB_NAME").ok();
    if let Err(e) = config::parse(&text, forced.as_deref(), config::route) { return say(h, &e) }
    match fs::write(win::conf_path(), text.replace('\n', "\r\n")) {
        Ok(()) => win::restart(),
        Err(e) => say(h, &format!("{}: {e}", win::conf_path().display())),
    }
}

/// Marked so that clipboard history, cloud sync and zero-board itself do not keep the key.
fn copy_secret(h: HWND, s: &str) {
    unsafe {
        if OpenClipboard(h) == 0 { return }
        EmptyClipboard();
        let t: Vec<u8> = wide(s).iter().flat_map(|c| c.to_le_bytes()).collect();
        clip::put(13, &t);
        for f in [w!("ExcludeClipboardContentFromMonitorProcessing"), w!("CanIncludeInClipboardHistory"), w!("CanUploadToCloudClipboard")] {
            clip::put(RegisterClipboardFormatW(f), &0u32.to_le_bytes());
        }
        CloseClipboard();
    }
}

unsafe extern "system" fn on_window(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_COMMAND => {
                let (id, code) = ((wp & 0xffff) as i32, (wp >> 16) as u32);
                match id {
                    MASTER if code == CBN_SELCHANGE => redraw(h),
                    ADD => add_pc(h),
                    // Enter in the IP box adds it (IsDialogMessageW turns Enter into IDOK).
                    1 if GetFocus() == GetDlgItem(h, NEW_IP) => add_pc(h),
                    LEFT => move_to(h, SEL.load(Relaxed).saturating_sub(1)),
                    RIGHT => move_to(h, SEL.load(Relaxed) + 1),
                    REMOVE => remove_pc(h),
                    NEW_KEY => { SetWindowTextW(GetDlgItem(h, KEY), wide(&config::new_key()).as_ptr()); }
                    COPY_KEY => copy_secret(h, &get(h, KEY)),
                    EDGES => if let Some(n) = NODE.lock().unwrap().as_ref() {
                        n.core().edges = SendMessageW(lp as HWND, BM_GETCHECK, 0, 0) == 1;
                    },
                    STARTUP => {
                        // The installer stops this copy and starts the installed one.
                        let on = SendMessageW(lp as HWND, BM_GETCHECK, 0, 0) == 1;
                        let _ = Command::new(env::current_exe().unwrap_or_default()).arg(if on { "install" } else { "uninstall" }).spawn();
                    }
                    SAVE => save(h),
                    _ => {}
                }
                0
            }
            WM_PAINT => { paint(h); 0 }
            WM_LBUTTONDOWN => {
                let (x, y) = in_row(lp);
                if let Some(i) = layout::hit(x, y, ips().len(), ROW_W) {
                    SEL.store(i, Relaxed);
                    DRAG.store(true, Relaxed);
                    SetCapture(h);
                    redraw(h);
                }
                0
            }
            // The box follows the cursor: it takes the position under it and the others make room.
            WM_MOUSEMOVE => {
                if DRAG.load(Relaxed) { move_to(h, layout::slot(in_row(lp).0, ips().len(), ROW_W)); }
                0
            }
            WM_LBUTTONUP => { if DRAG.swap(false, Relaxed) { ReleaseCapture(); } 0 }
            WM_CAPTURECHANGED => { DRAG.store(false, Relaxed); 0 }
            WM_TIMER => { refresh(h); 0 }
            WM_CLOSE => { DestroyWindow(h); 0 }
            WM_DESTROY => { PostQuitMessage(0); 0 }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }
}
