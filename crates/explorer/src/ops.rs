//! Действия с файлами. Копирует, переносит и удаляет сама Windows (IFileOperation): со своими окнами
//! прогресса, вопросами о замене, запросом прав и корзиной.
use crate::model::{self, join, leaf, parent, same};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemServices::*;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use wingfx::reg::Key;
use wingfx::{from_w, w, R};

#[derive(Debug, Clone, PartialEq)]
pub enum Undo { Deleted(Vec<(String, String)>), Moved(Vec<(String, String)>), Made(Vec<String>) }
impl Undo { pub fn title(&self) -> &'static str { match self { Undo::Deleted(_) => "Отменить удаление", Undo::Moved(v) if v.len() == 1 && parent(&v[0].0) == parent(&v[0].1) => "Отменить переименование", Undo::Moved(_) => "Отменить перемещение", Undo::Made(_) => "Отменить копирование" } } }
static UNDO: Mutex<Vec<Undo>> = Mutex::new(vec![]);
/// Что появилось после операции: (окно, пути, начать переименование).
static DONE: Mutex<Vec<(isize, Vec<String>, bool)>> = Mutex::new(vec![]);
pub fn undo_title() -> Option<&'static str> { UNDO.lock().unwrap().last().map(|u| u.title()) }
pub fn done(h: HWND) -> Vec<(Vec<String>, bool)> { let mut d = DONE.lock().unwrap(); let (a, b) = d.drain(..).partition(|x| x.0 == h.0 as isize); *d = b; let a: Vec<_> = a; a.into_iter().map(|x| (x.1, x.2)).collect() }
/// Номер сообщения «операция закончилась» (WM_APP + 5).
pub const MSG_DONE: u32 = WM_APP + 5;

fn pw(v: &[u16]) -> PCWSTR { PCWSTR(v.as_ptr()) }
/// Отдельный поток с COM: окна Windows не должны останавливать наше.
pub fn sta(f: impl FnOnce() + Send + 'static) { std::thread::spawn(move || unsafe { let _ = OleInitialize(None); f(); OleUninitialize(); }); }
pub fn item(p: &str) -> Result<IShellItem> { unsafe { SHCreateItemFromParsingName(pw(&w(p)), None) } }

#[derive(Default)]
struct Log { del: Vec<(String, String)>, mv: Vec<(String, String)>, made: Vec<String> }
#[implement(IFileOperationProgressSink)]
struct Sink(Arc<Mutex<Log>>);
unsafe fn path_of(i: Ref<IShellItem>) -> Option<String> { model::item_name(i.as_ref()?, SIGDN_FILESYSPATH).or_else(|| unsafe { model::item_name(i.as_ref()?, SIGDN_DESKTOPABSOLUTEPARSING) }) }
#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> Result<()> { Ok(()) }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> { Ok(()) }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostRenameItem(&self, _: u32, i: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, n: Ref<IShellItem>) -> Result<()> { if hr.is_ok() { unsafe { if let (Some(a), Some(b)) = (path_of(i), path_of(n)) { self.0.lock().unwrap().mv.push((a, b)); } } } Ok(()) }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostMoveItem(&self, _: u32, i: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, n: Ref<IShellItem>) -> Result<()> { if hr.is_ok() { unsafe { if let (Some(a), Some(b)) = (path_of(i), path_of(n)) { self.0.lock().unwrap().mv.push((a, b)); } } } Ok(()) }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, n: Ref<IShellItem>) -> Result<()> { if hr.is_ok() { unsafe { if let Some(b) = path_of(n) { self.0.lock().unwrap().made.push(b); } } } Ok(()) }
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PostDeleteItem(&self, _: u32, i: Ref<IShellItem>, hr: HRESULT, n: Ref<IShellItem>) -> Result<()> { if hr.is_ok() { unsafe { if let (Some(a), Some(b)) = (path_of(i), path_of(n)) { self.0.lock().unwrap().del.push((a, b)); } } } Ok(()) }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, hr: HRESULT, n: Ref<IShellItem>) -> Result<()> { if hr.is_ok() { unsafe { if let Some(b) = path_of(n) { self.0.lock().unwrap().made.push(b); } } } Ok(()) }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> { Ok(()) }
    fn ResetTimer(&self) -> Result<()> { Ok(()) }
    fn PauseTimer(&self) -> Result<()> { Ok(()) }
    fn ResumeTimer(&self) -> Result<()> { Ok(()) }
}

#[derive(Clone, Debug)]
pub enum Op {
    Copy(Vec<String>, String), Move(Vec<String>, String), Delete(Vec<String>, bool), Rename(String, String),
    /// Папка, имя, файл-образец, содержимое, это папка.
    New(String, String, Option<String>, Vec<u8>, bool),
}
/// Копии лишних элементов внутри уже выбранной папки не нужны, но и себя в себя переносить нельзя.
fn sane(v: &[String], to: &str) -> Vec<String> { v.iter().filter(|p| !model::under(to, p)).cloned().collect() }
fn perform(h: Option<HWND>, op: &Op, quiet: bool) -> Result<Log> {
    unsafe {
        let o: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        let mut fl = FOF_NOCONFIRMMKDIR;
        if let Some(h) = h { o.SetOwnerWindow(h)?; }
        if quiet { fl |= FOF_SILENT | FOF_NOCONFIRMATION | FOF_NOERRORUI; }
        let mut fx = FOFX_SHOWELEVATIONPROMPT.0 as u32;
        match op {
            Op::Delete(_, perm) => if *perm { fl |= FOF_WANTNUKEWARNING; } else { fl |= FOF_ALLOWUNDO | FOF_WANTNUKEWARNING; fx |= FOFX_RECYCLEONDELETE.0 as u32; },
            // Копия в ту же папку получает имя «— копия», во всех остальных случаях Windows спрашивает о замене.
            Op::Copy(v, to) if v.iter().all(|p| parent(p).is_some_and(|q| same(&q, to))) => fl |= FOF_ALLOWUNDO | FOF_RENAMEONCOLLISION,
            _ => fl |= FOF_ALLOWUNDO,
        }
        o.SetOperationFlags(FILEOPERATION_FLAGS(fl.0 as u32 | fx))?;
        let log = Arc::new(Mutex::new(Log::default()));
        let s: IFileOperationProgressSink = Sink(log.clone()).into();
        let _ck = o.Advise(&s)?;
        match op {
            Op::Copy(v, to) => { let d = item(to)?; for p in v { o.CopyItem(&item(p)?, &d, None, None)?; } }
            Op::Move(v, to) => { let d = item(to)?; for p in v { o.MoveItem(&item(p)?, &d, None, None)?; } }
            Op::Delete(v, _) => for p in v { o.DeleteItem(&item(p)?, None)?; },
            Op::Rename(p, n) => o.RenameItem(&item(p)?, pw(&w(n)), None)?,
            Op::New(d, n, t, _, dir) => { let t = t.as_ref().map(|t| w(t)); o.NewItem(&item(d)?, if *dir { FILE_ATTRIBUTE_DIRECTORY.0 } else { FILE_ATTRIBUTE_NORMAL.0 }, pw(&w(n)), t.as_ref().map_or(PCWSTR::null(), |t| pw(t)), None)? },
        }
        let r = o.PerformOperations();
        let l = std::mem::take(&mut *log.lock().unwrap());
        if l.del.is_empty() && l.mv.is_empty() && l.made.is_empty() { r?; }
        if let (Op::New(_, _, None, data, false), Some(p)) = (op, l.made.first()) { if !data.is_empty() { let _ = std::fs::write(p, data); } }
        Ok(l)
    }
}
fn note(op: &Op, l: &Log) -> Option<Undo> {
    let u = match op { Op::Delete(..) => Undo::Deleted(l.del.clone()), Op::Move(..) | Op::Rename(..) => Undo::Moved(l.mv.clone()), _ => Undo::Made(l.made.clone()) };
    let empty = match &u { Undo::Deleted(v) | Undo::Moved(v) => v.is_empty(), Undo::Made(v) => v.is_empty() };
    (!empty).then_some(u)
}
pub fn run(h: HWND, op: Op) {
    let op = match op { Op::Copy(v, to) => { let v = sane(&v, &to); Op::Copy(v, to) } Op::Move(v, to) => { let v = sane(&v, &to).into_iter().filter(|p| !parent(p).is_some_and(|q| same(&q, &to))).collect(); Op::Move(v, to) } o => o };
    if matches!(&op, Op::Copy(v, _) | Op::Move(v, _) | Op::Delete(v, _) if v.is_empty()) { return; }
    let h = h.0 as isize;
    sta(move || unsafe {
        let hw = HWND(h as _);
        let sel = match perform(Some(hw), &op, false) {
            Ok(l) => {
                if let Some(u) = note(&op, &l) { let mut s = UNDO.lock().unwrap(); s.push(u); if s.len() > 50 { s.remove(0); } }
                if matches!(op, Op::Delete(..)) { vec![] } else { l.mv.into_iter().map(|x| x.1).chain(l.made).collect() }
            }
            Err(_) => vec![],
        };
        DONE.lock().unwrap().push((h, sel, matches!(op, Op::New(..))));
        let _ = PostMessageW(Some(hw), MSG_DONE, WPARAM(0), LPARAM(0));
    });
}
fn revert(h: Option<HWND>, u: &Undo, quiet: bool) -> Vec<String> {
    let mut out = vec![];
    match u {
        Undo::Deleted(v) => for (orig, bin) in v {
            // «$R…» — сам файл, «$I…» — запись корзины о нём. Поверх существующего не восстанавливаем.
            unsafe {
                if let Some(p) = parent(orig) { let _ = std::fs::create_dir_all(p); }
                let (a, b) = (w(&model::long(bin)), w(&model::long(orig)));
                if MoveFileExW(pw(&a), pw(&b), MOVEFILE_COPY_ALLOWED).is_ok() {
                    if let (Some(d), Some(n)) = (parent(bin), leaf(bin).strip_prefix("$R")) { let _ = DeleteFileW(pw(&w(&join(&d, &format!("$I{n}"))))); }
                    out.push(orig.clone());
                }
            }
        },
        Undo::Moved(v) => for (a, b) in v.iter().rev() {
            let (Some(pa), Some(pb)) = (parent(a), parent(b)) else { continue };
            if same(&pa, &pb) { if perform(h, &Op::Rename(b.clone(), leaf(a).into()), quiet).is_ok() { out.push(a.clone()); } }
            else if let Ok(l) = perform(h, &Op::Move(vec![b.clone()], pa), quiet) { out.extend(l.mv.into_iter().map(|x| x.1)); }
        },
        Undo::Made(v) => { let v: Vec<_> = v.iter().filter(|p| std::path::Path::new(p.as_str()).exists()).cloned().collect(); if !v.is_empty() { let _ = perform(h, &Op::Delete(v, false), quiet); } }
    }
    out
}
pub fn undo(h: HWND) {
    let Some(u) = UNDO.lock().unwrap().pop() else { return };
    let h = h.0 as isize;
    sta(move || unsafe { let hw = HWND(h as _); let v = revert(Some(hw), &u, false); DONE.lock().unwrap().push((h, v, false)); let _ = PostMessageW(Some(hw), MSG_DONE, WPARAM(0), LPARAM(0)); });
}
/// Свободное имя: «Новая папка», «Новая папка (2)»…
pub fn free_name(dir: &str, base: &str, ext: &str) -> String {
    (1..).map(|i| if i == 1 { format!("{base}{ext}") } else { format!("{base} ({i}){ext}") }).find(|n| std::fs::symlink_metadata(model::long(&join(dir, n))).is_err()).unwrap()
}

// ---------- Буфер обмена ----------
fn effect_fmt() -> u32 { unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) } }
fn hdrop(v: &[String]) -> Vec<u8> {
    let d = DROPFILES { pFiles: size_of::<DROPFILES>() as u32, fWide: true.into(), ..Default::default() };
    let mut b = unsafe { std::slice::from_raw_parts(&d as *const _ as *const u8, size_of::<DROPFILES>()) }.to_vec();
    for p in v { for c in w(p) { b.extend(c.to_le_bytes()); } }
    b.extend([0, 0]);
    b
}
unsafe fn global(b: &[u8]) -> Result<HANDLE> { let g = GlobalAlloc(GMEM_MOVEABLE, b.len())?; std::ptr::copy_nonoverlapping(b.as_ptr(), GlobalLock(g) as *mut u8, b.len()); let _ = GlobalUnlock(g); Ok(HANDLE(g.0)) }
pub fn clip_put(h: HWND, v: &[String], cut: bool) -> bool {
    unsafe {
        if OpenClipboard(Some(h)).is_err() { return false; }
        let _ = EmptyClipboard();
        let ok = global(&hdrop(v)).and_then(|g| SetClipboardData(CF_HDROP.0 as u32, Some(g))).is_ok();
        if let Ok(g) = global(&(if cut { 2u32 } else { 5 }).to_le_bytes()) { let _ = SetClipboardData(effect_fmt(), Some(g)); }
        let _ = CloseClipboard();
        ok
    }
}
unsafe fn drop_list(d: HDROP) -> Vec<String> {
    (0..DragQueryFileW(d, u32::MAX, None)).map(|i| { let mut b = vec![0u16; DragQueryFileW(d, i, None) as usize + 1]; DragQueryFileW(d, i, Some(&mut b)); from_w(&b) }).collect()
}
pub fn clip_files() -> Option<(Vec<String>, bool)> {
    unsafe {
        IsClipboardFormatAvailable(CF_HDROP.0 as u32).ok()?;
        OpenClipboard(None).ok()?;
        let v = GetClipboardData(CF_HDROP.0 as u32).map(|h| drop_list(HDROP(h.0))).unwrap_or_default();
        let cut = GetClipboardData(effect_fmt()).ok().is_some_and(|h| { let g = HGLOBAL(h.0); let p = GlobalLock(g) as *const u32; let r = !p.is_null() && *p & 2 != 0 && *p & 1 == 0; let _ = GlobalUnlock(g); r });
        let _ = CloseClipboard();
        (!v.is_empty()).then_some((v, cut))
    }
}
pub fn can_paste() -> bool { unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() || IsClipboardFormatAvailable(RegisterClipboardFormatW(w!("FileGroupDescriptorW"))).is_ok() } }
pub fn paste(h: HWND, to: &str) {
    if let Some((v, cut)) = clip_files() {
        if cut { unsafe { if OpenClipboard(Some(h)).is_ok() { let _ = EmptyClipboard(); let _ = CloseClipboard(); } } }
        run(h, if cut { Op::Move(v, to.into()) } else { Op::Copy(v, to.into()) });
    } else { let (h, to) = (h.0 as isize, to.to_string()); sta(move || unsafe { if let Ok(m) = back_menu(&to) { let _ = verb(HWND(h as _), &m, "paste"); pump_some(); } }); }
}
/// Некоторые команды Windows доделывают работу сообщениями в том же потоке.
unsafe fn pump_some() { let t = std::time::Instant::now(); let mut m = MSG::default(); while t.elapsed().as_millis() < 1500 { while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&m); } std::thread::sleep(std::time::Duration::from_millis(15)); } }

// ---------- Меню и команды Windows ----------
fn array(v: &[String]) -> Result<IShellItemArray> {
    unsafe {
        let ids: Vec<*mut ITEMIDLIST> = v.iter().filter_map(|p| { let mut i = std::ptr::null_mut(); SHParseDisplayName(pw(&w(p)), None, &mut i, 0, None).ok().map(|_| i) }).collect();
        let c: Vec<*const ITEMIDLIST> = ids.iter().map(|p| *p as _).collect();
        let r = if c.is_empty() { Err(E_INVALIDARG.into()) } else { SHCreateShellItemArrayFromIDLists(&c) };
        for i in ids { ILFree(Some(i)); }
        r
    }
}
fn data(v: &[String]) -> Result<IDataObject> { unsafe { array(v)?.BindToHandler(None, &BHID_DataObject) } }
fn menu(v: &[String]) -> Result<IContextMenu> { unsafe { array(v)?.BindToHandler(None, &BHID_SFUIObject) } }
fn back_menu(dir: &str) -> Result<IContextMenu> { unsafe { let i: IShellFolder = item(dir)?.BindToHandler(None, &BHID_SFObject)?; i.CreateViewObject(HWND::default()) } }
unsafe fn verb(h: HWND, m: &IContextMenu, v: &str) -> Result<()> {
    let hm = CreatePopupMenu()?;
    let _ = m.QueryContextMenu(hm, 0, 1, 0x7FFF, CMF_NORMAL);
    let a = std::ffi::CString::new(v).unwrap();
    let wv = w(v);
    let i = CMINVOKECOMMANDINFOEX { cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32, fMask: SEE_MASK_UNICODE, hwnd: h, lpVerb: PCSTR(a.as_ptr() as _), lpVerbW: pw(&wv), nShow: SW_SHOWNORMAL.0, ..Default::default() };
    let r = m.InvokeCommand(&i as *const _ as _);
    let _ = DestroyMenu(hm);
    r
}
pub fn invoke(h: HWND, v: Vec<String>, name: &'static str) { let h = h.0 as isize; sta(move || unsafe { if let Ok(m) = menu(&v) { let _ = verb(HWND(h as _), &m, name); pump_some(); } let _ = PostMessageW(Some(HWND(h as _)), MSG_DONE, WPARAM(1), LPARAM(0)); }); }

thread_local!(static CM: RefCell<Option<IContextMenu>> = const { RefCell::new(None) });
unsafe extern "system" fn sub(h: HWND, m: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    if matches!(m, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) {
        if let Some(c) = CM.with(|c| c.borrow().clone()) {
            if let Ok(c) = c.cast::<IContextMenu3>() { let mut r = LRESULT(0); if c.HandleMenuMsg2(m, wp, lp, Some(&mut r)).is_ok() { return if m == WM_MENUCHAR { r } else { LRESULT((m != WM_INITMENUPOPUP) as isize) }; } }
            else if let Ok(c) = c.cast::<IContextMenu2>() { if c.HandleMenuMsg(m, wp, lp).is_ok() { return LRESULT(0); } }
        }
    }
    DefSubclassProc(h, m, wp, lp)
}
pub const M_RENAME: u32 = 0xF001; pub const M_OPEN: u32 = 0xF002; pub const M_REFRESH: u32 = 0xF003;
/// Полное меню Windows со всеми сторонними пунктами. Пустой `v` — меню самой папки.
pub fn full_menu(h: HWND, v: &[String], dir: &str, x: i32, y: i32, ext: bool) -> u32 {
    unsafe {
        let Ok(m) = (if v.is_empty() { back_menu(dir) } else { menu(v) }) else { return 0 };
        let Ok(hm) = CreatePopupMenu() else { return 0 };
        let mut f = if v.is_empty() { CMF_NORMAL } else { CMF_CANRENAME | CMF_EXPLORE };
        if ext { f |= CMF_EXTENDEDVERBS; }
        if m.QueryContextMenu(hm, 0, 1, 0x7FFF, f).is_err() { let _ = DestroyMenu(hm); return 0; }
        CM.with(|c| *c.borrow_mut() = Some(m.clone()));
        let _ = SetWindowSubclass(h, Some(sub), 77, 0);
        let c = TrackPopupMenuEx(hm, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, x, y, h, None).0 as u32;
        let _ = RemoveWindowSubclass(h, Some(sub), 77);
        CM.with(|c| *c.borrow_mut() = None);
        let mut out = 0;
        if c > 0 {
            let mut b = [0u16; 128];
            let _ = m.GetCommandString((c - 1) as usize, GCS_VERBW, None, PSTR(b.as_mut_ptr() as _), 128);
            match from_w(&b).to_lowercase().as_str() {
                "rename" => out = M_RENAME,
                "open" | "explore" if v.iter().all(|p| std::path::Path::new(p).is_dir()) && !v.is_empty() => out = M_OPEN,
                _ => {
                    let d = w(dir);
                    let i = CMINVOKECOMMANDINFOEX { cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32, fMask: SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE, hwnd: h, lpVerb: PCSTR((c - 1) as usize as _), lpVerbW: PCWSTR((c - 1) as usize as _), lpDirectoryW: pw(&d), nShow: SW_SHOWNORMAL.0, ptInvoke: POINT { x, y }, ..Default::default() };
                    let _ = m.InvokeCommand(&i as *const _ as _);
                    out = M_REFRESH;
                }
            }
        }
        let _ = DestroyMenu(hm);
        out
    }
}
/// Открывает файл так же, как двойной щелчок в Windows.
pub fn open(h: HWND, p: &str, vb: Option<&'static str>) { exec(h, p, vb, None, parent(p)); }
pub fn exec(h: HWND, file: &str, vb: Option<&str>, args: Option<&str>, dir: Option<String>) {
    let (h, f, vb, a, d) = (h.0 as isize, w(file), vb.map(w), args.map(w), dir.map(|d| w(&d)));
    sta(move || unsafe {
        let z = |v: &Option<Vec<u16>>| v.as_ref().map_or(PCWSTR::null(), |v| pw(v));
        let mut i = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOASYNC, hwnd: HWND(h as _), lpVerb: z(&vb), lpFile: pw(&f), lpParameters: z(&a), lpDirectory: z(&d), nShow: SW_SHOWNORMAL.0, ..Default::default() };
        let _ = ShellExecuteExW(&mut i);
    });
}
pub fn props(h: HWND, v: Vec<String>) {
    unsafe {
        if let [p] = &v[..] {
            let (f, vb) = (w(p), w("properties"));
            let mut i = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_INVOKEIDLIST, hwnd: h, lpVerb: pw(&vb), lpFile: pw(&f), nShow: SW_SHOWNORMAL.0, ..Default::default() };
            let _ = ShellExecuteExW(&mut i);
        } else if let Ok(d) = data(&v) { let _ = SHMultiFileProperties(&d, 0); }
    }
}
/// Куда ведёт ярлык, если это папка.
pub fn link_dir(p: &str) -> Option<String> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL).ok()?;
        l.cast::<IPersistFile>().ok()?.Load(pw(&w(p)), STGM_READ).ok()?;
        let mut b = [0u16; 1024];
        l.GetPath(&mut b, std::ptr::null_mut(), 0).ok()?;
        let t = from_w(&b);
        std::path::Path::new(&t).is_dir().then_some(t)
    }
}
/// Программы, которыми открывается файл: название и путь к программе.
pub fn handlers(ext: &str) -> Vec<(String, String)> {
    let mut v = vec![];
    each_handler(ext, |a, n| { let p = unsafe { a.GetName().ok().and_then(|s| { let r = s.to_string().ok(); CoTaskMemFree(Some(s.0 as _)); r }) }.unwrap_or_default(); v.push((n.into(), p)); true });
    v
}
fn each_handler(ext: &str, mut f: impl FnMut(&IAssocHandler, &str) -> bool) {
    unsafe {
        let Ok(e) = SHAssocEnumHandlers(pw(&w(ext)), ASSOC_FILTER_RECOMMENDED) else { return };
        loop { let mut a = [None]; let mut n = 0; if e.Next(&mut a, Some(&mut n)).is_err() || n == 0 { return; } let Some(a) = &a[0] else { return }; let s = a.GetUIName().ok().and_then(|s| { let r = s.to_string().ok(); CoTaskMemFree(Some(s.0 as _)); r }).unwrap_or_default(); if !f(a, &s) { return; } }
    }
}
pub fn open_with(p: String, name: String) { sta(move || each_handler(model::ext(leaf(&p)), |a, n| { if n != name { return true; } unsafe { if let Ok(d) = data(&[p.clone()]) { let _ = a.Invoke(&d); } } false })); }
pub fn open_with_dialog(h: HWND, p: String) { let h = h.0 as isize; sta(move || unsafe { let f = w(&p); let i = OPENASINFO { pcszFile: pw(&f), pcszClass: PCWSTR::null(), oaifInFlags: OAIF_EXEC | OAIF_ALLOW_REGISTRATION }; let _ = SHOpenWithDialog(Some(HWND(h as _)), &i); }); }
/// Архив делает та же часть Windows, что и пункт «Отправить → Сжатая ZIP-папка».
pub fn zip(v: Vec<String>) {
    sta(move || unsafe {
        const ZIP: GUID = GUID::from_u128(0x888DCA60_FC0A_11CF_8F0F_00C04FD7D062);
        let Ok(d) = data(&v) else { return };
        let Ok(t) = CoCreateInstance::<_, IDropTarget>(&ZIP, None, CLSCTX_ALL) else { return };
        let mut e = DROPEFFECT_COPY;
        if t.DragEnter(&d, MK_LBUTTON, POINTL::default(), &mut e).is_ok() { let mut e = DROPEFFECT_COPY; let _ = t.Drop(&d, MODIFIERKEYS_FLAGS(0), POINTL::default(), &mut e); pump_some(); }
    });
}

// ---------- «Создать» ----------
#[derive(Clone, Debug)]
pub struct Tpl { pub ext: String, pub title: String, file: Option<String>, data: Vec<u8> }
fn templates() -> Vec<Tpl> {
    let mut v: Vec<Tpl> = vec![];
    let list = Key::open(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Discardable\PostSetup\ShellNew").and_then(|k| k.bytes("Classes")).map(|(_, b)| b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).unwrap_or_default();
    let mut exts: Vec<String> = list.split(|c| *c == 0).map(String::from_utf16_lossy).filter(|e| e.starts_with('.') && e != ".lnk" && e != ".library-ms").collect();
    if !exts.iter().any(|e| e == ".txt") { exts.push(".txt".into()); }
    for e in exts {
        let id = Key::open(HKEY_CLASSES_ROOT, &e).and_then(|k| k.str("")).unwrap_or_default();
        let k = [format!(r"{e}\ShellNew"), format!(r"{e}\{id}\ShellNew")].iter().find_map(|p| Key::open(HKEY_CLASSES_ROOT, p).filter(|k| k.bytes("NullFile").is_some() || k.bytes("FileName").is_some() || k.bytes("Data").is_some()));
        if k.is_none() && e != ".txt" { continue; }
        let mut t = Tpl { title: if e == ".txt" { "Текстовый документ".into() } else { model::type_name(&e, false).to_string() }, ext: e, file: None, data: vec![] };
        if let Some(k) = k {
            if let Some(f) = k.str("FileName") {
                let app = std::env::var("APPDATA").unwrap_or_default();
                let win = std::env::var("SystemRoot").unwrap_or_default();
                let f = if f.contains('%') { f.replace("%SystemRoot%", &win).replace("%APPDATA%", &app) } else { f };
                t.file = [f.clone(), format!(r"{win}\ShellNew\{f}"), format!(r"{app}\Microsoft\Windows\Templates\{f}")].into_iter().find(|p| p.contains('\\') && std::path::Path::new(p).is_file());
            }
            if let Some((ty, d)) = k.bytes("Data") { t.data = if ty == REG_SZ.0 { from_w(&d.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).into_bytes() } else { d }; }
        }
        v.push(t);
    }
    v.sort_by_key(|t| model::sort_key(&t.title));
    v
}
pub fn new_list() -> Vec<Tpl> { static C: std::sync::OnceLock<Vec<Tpl>> = std::sync::OnceLock::new(); C.get_or_init(templates).clone() }
pub fn new_folder(h: HWND, dir: &str) { run(h, Op::New(dir.into(), free_name(dir, "Новая папка", ""), None, vec![], true)); }
pub fn new_file(h: HWND, dir: &str, t: &Tpl) {
    let mut c = t.title.chars();
    let low: String = c.next().map(|f| if c.clone().next().is_some_and(|s| s.is_uppercase()) { f.to_string() } else { f.to_lowercase().collect() }).unwrap_or_default() + c.as_str();
    let n = free_name(dir, &if t.ext == ".txt" { "Новый текстовый документ".into() } else { format!("Новый {low}") }, &t.ext);
    run(h, Op::New(dir.into(), n, t.file.clone(), t.data.clone(), false));
}
pub fn new_link(h: HWND, dir: &str) {
    // Мастер ярлыков правит заранее созданный пустой файл.
    let p = join(dir, &free_name(dir, "Новый ярлык", ".lnk"));
    if std::fs::write(&p, b"").is_ok() { exec(h, "rundll32.exe", None, Some(&format!("appwiz.cpl,NewLinkHere {p}")), Some(dir.into())); }
}

// ---------- Перетаскивание ----------
pub fn drag(v: &[String]) {
    unsafe { if let Ok(d) = data(v) { let _ = SHDoDragDrop(None, &d, None, DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0)); } }
}
/// Куда можно бросать: прямоугольник (DIP) и путь папки или программы. Последние — сверху.
#[derive(Default)]
pub struct Drops { pub at: Vec<(R, String, bool)>, pub hot: Option<String> }
pub type Map = Rc<RefCell<Drops>>;
#[implement(IDropTarget)]
struct Target { h: HWND, map: Map, help: Option<IDropTargetHelper>, cur: RefCell<Cur> }
#[derive(Default)]
struct Cur { data: Option<IDataObject>, files: Vec<String>, to: Option<(String, bool)>, shell: Option<IDropTarget>, right: bool }
unsafe fn files_of(d: &IDataObject) -> Vec<String> {
    let f = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    let Ok(mut m) = d.GetData(&f) else { return vec![] };
    let v = drop_list(HDROP(m.u.hGlobal.0));
    ReleaseStgMedium(&mut m);
    v
}
impl Target {
    fn dip(&self, p: &POINTL) -> (f32, f32) { let mut q = POINT { x: p.x, y: p.y }; unsafe { let _ = ScreenToClient(self.h, &mut q); } let s = wingfx::win::scale(self.h); (q.x as f32 / s, q.y as f32 / s) }
    fn over(&self, k: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) {
        unsafe {
            let allow = *e;
            let (x, y) = self.dip(p);
            let to = self.map.borrow().at.iter().rev().find(|a| a.0.has(x, y)).map(|a| (a.1.clone(), a.2)).filter(|a| !a.0.is_empty());
            let mut c = self.cur.borrow_mut();
            if c.to != to {
                if let Some(s) = c.shell.take() { let _ = s.DragLeave(); }
                c.to = to;
                let hot = c.to.as_ref().map(|t| t.0.clone());
                self.map.borrow_mut().hot = hot;
                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(self.h), None, false);
                // Программы, архивы и нефайловые данные (вложение письма, картинка со страницы) принимает сама Windows.
                if let Some((t, dir)) = &c.to { if !*dir || c.files.is_empty() || c.right { c.shell = item(t).and_then(|i| i.BindToHandler(None, &BHID_SFUIObject)).or_else(|_| item(t).and_then(|i| { let f: IShellFolder = i.BindToHandler(None, &BHID_SFObject)?; f.CreateViewObject(self.h) })).ok(); let mut a = allow; if let (Some(s), Some(d)) = (&c.shell, &c.data) { if s.DragEnter(d, k, *p, &mut a).is_err() { c.shell = None; } } } }
            }
            *e = match (&c.shell, &c.to) { (Some(s), _) => { let mut a = allow; if s.DragOver(k, *p, &mut a).is_ok() { a } else { DROPEFFECT_NONE } } (None, Some((t, true))) if !c.files.is_empty() => effect(&c.files, t, k, allow), _ => DROPEFFECT_NONE };
        }
    }
    fn clear(&self) { *self.cur.borrow_mut() = Cur::default(); self.map.borrow_mut().hot = None; unsafe { let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(self.h), None, false); } }
}
/// Правило Windows: на том же диске — перенос, на другой — копия; Ctrl и Shift меняют это.
fn effect(v: &[String], to: &str, k: MODIFIERKEYS_FLAGS, allow: DROPEFFECT) -> DROPEFFECT {
    let (c, s) = (k.0 & MK_CONTROL.0 != 0, k.0 & MK_SHIFT.0 != 0);
    if v.iter().any(|p| model::under(to, p)) { return DROPEFFECT_NONE; }
    if !c && v.iter().all(|p| parent(p).is_some_and(|q| same(&q, to))) { return DROPEFFECT_NONE; }
    let same_disk = v.iter().all(|p| p.get(..2).is_some_and(|a| to.get(..2).is_some_and(|b| a.eq_ignore_ascii_case(b))));
    let want = if c && !s { DROPEFFECT_COPY } else if s && !c || same_disk { DROPEFFECT_MOVE } else { DROPEFFECT_COPY };
    if allow.0 & want.0 != 0 { want } else if allow.0 & DROPEFFECT_COPY.0 != 0 { DROPEFFECT_COPY } else { DROPEFFECT_NONE }
}
#[allow(non_snake_case)]
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, d: Ref<IDataObject>, k: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            *self.cur.borrow_mut() = Cur { files: d.as_ref().map(|d| files_of(d)).unwrap_or_default(), data: d.cloned(), right: k.0 & MK_RBUTTON.0 != 0, ..Default::default() };
            self.over(k, p, e);
            if let (Some(h), Some(d)) = (&self.help, d.as_ref()) { let _ = h.DragEnter(self.h, d, &POINT { x: p.x, y: p.y }, *e); }
        }
        Ok(())
    }
    fn DragOver(&self, k: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> Result<()> { self.over(k, p, e); unsafe { if let Some(h) = &self.help { let _ = h.DragOver(&POINT { x: p.x, y: p.y }, *e); } } Ok(()) }
    fn DragLeave(&self) -> Result<()> { unsafe { if let Some(h) = &self.help { let _ = h.DragLeave(); } if let Some(s) = self.cur.borrow_mut().shell.take() { let _ = s.DragLeave(); } } self.clear(); Ok(()) }
    fn Drop(&self, d: Ref<IDataObject>, k: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            let allow = *e;
            self.over(k, p, e);
            if let (Some(h), Some(d)) = (&self.help, d.as_ref()) { let _ = h.Drop(d, &POINT { x: p.x, y: p.y }, *e); }
            let c = std::mem::take(&mut *self.cur.borrow_mut());
            self.clear();
            match (c.shell, c.to, *e) {
                (Some(s), ..) => { if let Some(d) = d.as_ref() { *e = allow; let _ = s.Drop(d, k, *p, e); } }
                (None, Some((t, _)), DROPEFFECT_MOVE) => { run(self.h, Op::Move(c.files, t)); *e = DROPEFFECT_NONE; }
                (None, Some((t, _)), DROPEFFECT_COPY) => run(self.h, Op::Copy(c.files, t)),
                _ => *e = DROPEFFECT_NONE,
            }
        }
        Ok(())
    }
}
pub fn accept(h: HWND, map: Map) { unsafe { let help = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_ALL).ok(); let t: IDropTarget = Target { h, map, help, cur: RefCell::default() }.into(); let _ = RegisterDragDrop(h, &t); } }

#[cfg(test)]
mod tests {
    use super::*;
    fn tmp(n: &str) -> String { let p = std::env::temp_dir().join(format!("rwops-{}-{n}", std::process::id())); let _ = std::fs::remove_dir_all(&p); std::fs::create_dir_all(&p).unwrap(); p.to_str().unwrap().into() }
    fn has(p: &str) -> bool { std::path::Path::new(p).exists() }
    /// Все операции и их отмена — только в собственной временной папке.
    #[test] fn operations_and_undo() {
        unsafe { let _ = OleInitialize(None); }
        let d = tmp("a");
        let (f, s) = (join(&d, "файл.txt"), join(&d, "папка"));
        std::fs::write(&f, "привет").unwrap(); std::fs::create_dir(&s).unwrap();
        let go = |op: Op| { let l = perform(None, &op, true).unwrap(); note(&op, &l).unwrap() };
        let u = go(Op::Copy(vec![f.clone()], s.clone())); assert!(has(&join(&s, "файл.txt")) && has(&f));
        revert(None, &u, true); assert!(!has(&join(&s, "файл.txt")) && has(&f));
        let u = go(Op::Copy(vec![f.clone()], d.clone())); let Undo::Made(v) = &u else { panic!() }; assert!(v[0] != f && has(&v[0])); revert(None, &u, true);
        let u = go(Op::Move(vec![f.clone()], s.clone())); assert!(!has(&f)); assert_eq!(revert(None, &u, true), [f.clone()]); assert!(has(&f));
        let u = go(Op::Rename(f.clone(), "другой.txt".into())); assert_eq!(u.title(), "Отменить переименование"); assert!(has(&join(&d, "другой.txt"))); revert(None, &u, true); assert!(has(&f));
        let u = go(Op::Delete(vec![f.clone()], false)); assert!(!has(&f), "{u:?}"); revert(None, &u, true); assert_eq!(std::fs::read_to_string(&f).unwrap(), "привет");
        go(Op::New(d.clone(), free_name(&d, "папка", ""), None, vec![], true)); assert!(has(&join(&d, "папка (2)")));
        go(Op::New(d.clone(), "д.txt".into(), None, b"xyz".to_vec(), false)); assert_eq!(std::fs::read(join(&d, "д.txt")).unwrap(), b"xyz");
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test] fn drop_rules() {
        let v = vec![r"C:\a\x.txt".to_string()]; let all = DROPEFFECT(7); let n = MODIFIERKEYS_FLAGS(0);
        assert_eq!(effect(&v, r"C:\b", n, all), DROPEFFECT_MOVE); assert_eq!(effect(&v, r"D:\b", n, all), DROPEFFECT_COPY);
        assert_eq!(effect(&v, r"C:\b", MK_CONTROL, all), DROPEFFECT_COPY); assert_eq!(effect(&v, r"D:\b", MK_SHIFT, all), DROPEFFECT_MOVE);
        assert_eq!(effect(&v, r"C:\a", n, all), DROPEFFECT_NONE); assert_eq!(effect(&[r"C:\a".to_string()], r"C:\a\b", n, all), DROPEFFECT_NONE);
        assert!(sane(&[r"C:\a".to_string()], r"C:\a\b").is_empty());
    }
    #[test] fn file_list_format() { let v = vec![r"C:\папка\a.txt".to_string(), r"C:\b".to_string()]; let b = hdrop(&v); assert_eq!(unsafe { drop_list(HDROP(b.as_ptr() as _)) }, v); assert_eq!(b.len(), 20 + (v[0].encode_utf16().count() + 1 + v[1].len() + 1 + 1) * 2); }
    #[test] fn templates_exist() { let v = templates(); assert!(v.iter().any(|t| t.ext == ".txt")); assert!(v.iter().all(|t| !t.title.is_empty())); }
}
