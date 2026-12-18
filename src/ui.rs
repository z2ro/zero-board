//! Settings window: the PCs, the master and the key. Saving writes zero-board.conf and restarts.
use crate::{clip, config, net::Node, win::{self, wide}};
use std::{
    env, fs, mem::{size_of, zeroed}, os::windows::process::CommandExt, process::Command, ptr::{null, null_mut},
    sync::{Arc, Mutex, atomic::{AtomicIsize, Ordering::Relaxed}},
};
use windows_sys::{
    Win32::{
        Foundation::*, Graphics::Gdi::*, System::{DataExchange::*, LibraryLoader::GetModuleHandleW},
        UI::{HiDpi::*, Input::KeyboardAndMouse::{EnableWindow, SetFocus}, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};

const IPS: i32 = 2;
const MASTER: i32 = 4;
const KEY: i32 = 6;
const NEW_KEY: i32 = 7;
const COPY_KEY: i32 = 8;
const EDGES: i32 = 9;
const STARTUP: i32 = 10;
const STATUS: i32 = 11;
const SAVE: i32 = 12;

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static NODE: Mutex<Option<Arc<Node>>> = Mutex::new(None);
static PROBLEM: Mutex<String> = Mutex::new(String::new());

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
        c.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
        RegisterClassW(&c);
        let dpi = GetDpiForSystem();
        let px = |v: i32| v * dpi as i32 / 96;
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut r = RECT { left: 0, top: 0, right: px(480), bottom: px(430) };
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
        let [key, layout, master] = config::fields(&text);
        let me = config::my_ip().unwrap_or_default();
        let layout = layout.unwrap_or(me.clone());

        label("PCs: o IP de cada um, da esquerda para a direita, separados por espaço", 12);
        add(w!("EDIT"), &layout, WS_TABSTOP | ES_AUTOHSCROLL as u32, IPS, 12, 32, 456, 24);
        label(&format!("O IP deste PC é {}. A lista é a mesma em todos os PCs.", if me.is_empty() { "?" } else { &me }), 58);
        label("PC principal (o que tem o mouse e o teclado)", 88);
        add(w!("COMBOBOX"), "", WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32, MASTER, 12, 108, 220, 200);
        label("Chave: a mesma em todos os PCs. Trate como senha.", 142);
        add(w!("EDIT"), &key.unwrap_or_else(config::new_key), WS_TABSTOP | ES_PASSWORD as u32 | ES_AUTOHSCROLL as u32, KEY, 12, 162, 456, 24);
        add(w!("BUTTON"), "Copiar chave", WS_TABSTOP, COPY_KEY, 12, 194, 120, 26);
        add(w!("BUTTON"), "Nova chave", WS_TABSTOP, NEW_KEY, 140, 194, 120, 26);
        let edges = add(w!("BUTTON"), "Passar o cursor pela borda da tela (Ctrl+Alt+F12)", WS_TABSTOP | BS_AUTOCHECKBOX as u32, EDGES, 12, 234, 456, 22);
        let startup = add(w!("BUTTON"), "Iniciar com o Windows (pede administrador)", WS_TABSTOP | BS_AUTOCHECKBOX as u32, STARTUP, 12, 260, 456, 22);
        add(w!("STATIC"), "", 0x10 /* SS_ETCHEDHORZ */, 0, 12, 292, 456, 2);
        add(w!("STATIC"), "", 0, STATUS, 12, 302, 456, 76);
        add(w!("BUTTON"), "Salvar e reiniciar", WS_TABSTOP | BS_DEFPUSHBUTTON as u32, SAVE, 318, 392, 150, 28);

        fill_master(h, master.as_deref());
        let node = NODE.lock().unwrap().clone();
        let check = |c: HWND, on: bool| { SendMessageW(c, BM_SETCHECK, on as usize, 0); };
        check(edges, node.as_ref().is_none_or(|n| n.core().edges));
        if node.is_none() { EnableWindow(edges, 0); EnableWindow(startup, 0); }
        let installed = Command::new("schtasks").args(["/query", "/tn", "zero-board"]).creation_flags(0x0800_0000)
            .output().is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("zero-board"));
        check(startup, installed);
        refresh(h);
        SetTimer(h, 1, 1000, None);
        SetFocus(GetDlgItem(h, IPS));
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

fn ips(h: HWND) -> Vec<String> { get(h, IPS).split_whitespace().map(String::from).collect() }

/// The master list follows the IP list; the choice is kept while it is still in it.
fn fill_master(h: HWND, keep: Option<&str>) {
    unsafe {
        let combo = GetDlgItem(h, MASTER);
        let keep = keep.map(String::from).unwrap_or_else(|| get(h, MASTER));
        SendMessageW(combo, CB_RESETCONTENT, 0, 0);
        let list = ips(h);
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
    let (list, key, master) = (ips(h), get(h, KEY), get(h, MASTER));
    if list.len() < 2 { return say(h, "Ponha o IP de pelo menos dois PCs.") }
    let text = config::text(&key, &list, &master);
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
                    IPS if code == EN_CHANGE => fill_master(h, None),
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
            WM_TIMER => { refresh(h); 0 }
            WM_CLOSE => { DestroyWindow(h); 0 }
            WM_DESTROY => { PostQuitMessage(0); 0 }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }
}
