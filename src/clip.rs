//! Clipboard: text, images and files. Runs on its own thread, away from the input hooks.
use crate::{net::{MAX_CLIP, Node}, win::{log, wide}};
use std::{
    env, fs, mem::{size_of, zeroed}, path::{Path, PathBuf}, ptr::{null, null_mut}, sync::{Arc, Mutex, OnceLock, atomic::{AtomicIsize, AtomicU32, Ordering::Relaxed}},
    thread, time::Duration,
};
use windows_sys::{
    Win32::{
        Foundation::*, System::{DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};

const TEXT: u32 = 13;
const DIB: u32 = 8;
const FILES: u32 = 15;

static NODE: OnceLock<Arc<Node>> = OnceLock::new();
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static INBOX: Mutex<Option<Vec<u8>>> = Mutex::new(None);

pub fn receive(b: Vec<u8>) {
    *INBOX.lock().unwrap_or_else(|e| e.into_inner()) = Some(b);
    unsafe { PostMessageW(WINDOW.load(Relaxed) as HWND, WM_APP, 0, 0) };
}

pub fn start(node: Arc<Node>) {
    let _ = NODE.set(node);
    let _ = fs::remove_dir_all(inbox_dir());
    thread::spawn(|| unsafe {
        let mut c: WNDCLASSW = zeroed();
        c.lpfnWndProc = Some(on_window);
        c.hInstance = GetModuleHandleW(null());
        c.lpszClassName = w!("zero-board-clip");
        RegisterClassW(&c);
        let h = CreateWindowExW(0, c.lpszClassName, null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), c.hInstance, null());
        WINDOW.store(h as isize, Relaxed);
        AddClipboardFormatListener(h);
        let mut m: MSG = zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 { DispatchMessageW(&m); }
    });
}

unsafe extern "system" fn on_window(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_CLIPBOARDUPDATE if GetClipboardOwner() != h => {
                if let Some(b) = with_clipboard(h, || read()).flatten().and_then(load_files) { NODE.get().unwrap().core().send_clip(&b, None) }
                0
            }
            WM_APP => {
                let b = INBOX.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some((format, data)) = b.and_then(|b| unpack(&b)) { with_clipboard(h, || { EmptyClipboard(); put(format, &data) }); }
                0
            }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }
}

/// Other programs hold the clipboard for a moment after copying, so try for a while.
fn with_clipboard<T>(h: HWND, f: impl FnOnce() -> T) -> Option<T> {
    for _ in 0..25 {
        if unsafe { OpenClipboard(h) } != 0 {
            let r = f();
            unsafe { CloseClipboard() };
            return Some(r);
        }
        thread::sleep(Duration::from_millis(20));
    }
    log("área de transferência ocupada por outro programa");
    None
}

enum Copied { Data(Vec<u8>), Files(Vec<PathBuf>) }

unsafe fn read() -> Option<Copied> {
    unsafe {
        let has = |f| IsClipboardFormatAvailable(f) != 0;
        // Password managers set this to ask that nobody records the copy.
        if has(RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"))) { return None }
        if has(FILES) {
            let d = GetClipboardData(FILES) as HDROP;
            let files = (0..DragQueryFileW(d, u32::MAX, null_mut(), 0)).map(|i| {
                let mut p = vec![0u16; DragQueryFileW(d, i, null_mut(), 0) as usize + 1];
                DragQueryFileW(d, i, p.as_mut_ptr(), p.len() as u32);
                p.pop();
                PathBuf::from(String::from_utf16_lossy(&p))
            });
            return Some(Copied::Files(files.collect()));
        }
        let format = if has(TEXT) { TEXT } else if has(DIB) { DIB } else { return None };
        let g = GetClipboardData(format);
        let (p, n) = (GlobalLock(g) as *const u8, GlobalSize(g));
        if p.is_null() { return None }
        let mut data = vec![format as u8];
        if n <= MAX_CLIP { data.extend(std::slice::from_raw_parts(p, n)) } else { log("cópia maior que 100 MB: não enviada") }
        GlobalUnlock(g);
        if format == TEXT {
            let end = data[1..].chunks_exact(2).position(|c| c == [0, 0]).unwrap_or((data.len() - 1) / 2);
            data.truncate(1 + end * 2);
        }
        (data.len() > 1).then_some(Copied::Data(data))
    }
}

fn load_files(c: Copied) -> Option<Vec<u8>> {
    let files = match c { Copied::Data(d) => return Some(d), Copied::Files(f) => f };
    let size: u64 = files.iter().filter_map(|f| fs::metadata(f).ok()).map(|m| m.len()).sum();
    // ponytail: files only, whole in memory; folders or >100 MB need a streaming transfer.
    if size > MAX_CLIP as u64 || files.iter().any(|f| !f.is_file()) { log("pasta ou mais de 100 MB: cópia não enviada"); return None }
    let mut out = vec![FILES as u8];
    for f in files {
        let (name, data) = (f.file_name()?.to_str()?.as_bytes().to_vec(), fs::read(&f).map_err(|e| log(&format!("{}: {e}", f.display()))).ok()?);
        out.extend((name.len() as u32).to_le_bytes());
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(name);
        out.extend(data);
    }
    (out.len() > 1 && out.len() <= MAX_CLIP + (1 << 20)).then_some(out)
}

fn inbox_dir() -> PathBuf { env::temp_dir().join("zero-board-arquivos") }

/// Plain file names only: no folders, streams (`a:b`) or device names (`CON`).
fn safe(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let numbered = |p| stem.strip_prefix(p).is_some_and(|r: &str| r.chars().count() == 1);
    !name.is_empty() && !name.ends_with(['.', ' ']) && !name.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c))
        && !["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) && !numbered("COM") && !numbered("LPT")
        && Path::new(name).file_name().is_some_and(|f| f == name)
}

/// Turns a message into a clipboard format and its bytes, saving files to a temp folder.
fn unpack(b: &[u8]) -> Option<(u32, Vec<u8>)> {
    let (&format, mut b) = b.split_first()?;
    match format as u32 {
        TEXT => Some((TEXT, [b, &[0, 0]].concat())),
        DIB => Some((DIB, b.to_vec())),
        FILES => {
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = inbox_dir().join(N.fetch_add(1, Relaxed).to_string());
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).ok()?;
            let mut list = String::new();
            while !b.is_empty() {
                let len = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize);
                let (n, d) = (len(0)?, len(4)?);
                let (name, data) = (std::str::from_utf8(b.get(8..8 + n)?).ok()?, b.get(8 + n..8 + n + d)?);
                if !safe(name) { log("nome de arquivo recusado"); return None }
                let p = dir.join(name);
                fs::write(&p, data).map_err(|e| log(&format!("{}: {e}", p.display()))).ok()?;
                list.push_str(p.to_str()?);
                list.push('\0');
                b = &b[8 + n + d..];
            }
            // DROPFILES header: 20 bytes, offset of the list first, "wide" flag last.
            let mut out = vec![0u8; size_of::<DROPFILES>()];
            out[0] = size_of::<DROPFILES>() as u8;
            out[16] = 1;
            out.extend(wide(&list).iter().flat_map(|c| c.to_le_bytes()));
            Some((FILES, out))
        }
        _ => None,
    }
}

pub unsafe fn put(format: u32, data: &[u8]) {
    unsafe {
        let g = GlobalAlloc(GMEM_MOVEABLE, data.len());
        let p = if g.is_null() { return } else { GlobalLock(g) as *mut u8 };
        std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        GlobalUnlock(g);
        // On success the clipboard owns the memory.
        if SetClipboardData(format, g).is_null() { GlobalFree(g); }
    }
}
