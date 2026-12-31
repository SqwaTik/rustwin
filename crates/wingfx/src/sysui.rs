//! Окна самой Windows, нужные нескольким программам: «Сохранить как», «Поделиться», распознавание текста.
use crate::img::{Fmt, Img};
use crate::w;
use std::path::{Path, PathBuf};
use windows::core::{Interface, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;

pub fn fmt_of(p: &Path) -> Option<Fmt> { match p.extension()?.to_string_lossy().to_lowercase().as_str() { "png" => Some(Fmt::Png), "jpg" | "jpeg" | "jfif" => Some(Fmt::Jpg), "bmp" => Some(Fmt::Bmp), "tif" | "tiff" => Some(Fmt::Tiff), _ => None } }
/// Окно «Сохранить как». Возвращает путь с понятным расширением.
pub fn ask_save(h: HWND, near: &Path, name: &str) -> Option<PathBuf> {
    unsafe {
        let d: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL).ok()?;
        let v = [("PNG", "*.png"), ("JPEG", "*.jpg"), ("BMP", "*.bmp"), ("TIFF", "*.tif")].map(|x| (w(x.0), w(x.1)));
        let f: Vec<Common::COMDLG_FILTERSPEC> = v.iter().map(|x| Common::COMDLG_FILTERSPEC { pszName: PCWSTR(x.0.as_ptr()), pszSpec: PCWSTR(x.1.as_ptr()) }).collect();
        d.SetFileTypes(&f).ok()?;
        let k = match fmt_of(near) { Some(Fmt::Jpg) => 1, Some(Fmt::Bmp) => 2, Some(Fmt::Tiff) => 3, _ => 0 };
        d.SetFileTypeIndex(k + 1).ok()?;
        d.SetDefaultExtension(PCWSTR(w(["png", "jpg", "bmp", "tif"][k as usize]).as_ptr())).ok()?;
        d.SetFileName(PCWSTR(w(name).as_ptr())).ok()?;
        if let Some(i) = near.parent().and_then(|p| SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w(&p.to_string_lossy()).as_ptr()), None).ok()) { let _ = d.SetFolder(&i); }
        d.Show(Some(h)).ok()?;
        let s = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let p = PathBuf::from(s.to_string().ok()?); CoTaskMemFree(Some(s.0 as _));
        Some(if fmt_of(&p).is_some() { p } else { p.with_extension("png") })
    }
}
/// Системное окно «Поделиться».
pub fn share(h: HWND, p: &Path) -> Result<()> {
    use windows::ApplicationModel::DataTransfer::*;
    use windows::Storage::*;
    let f = StorageFile::GetFileFromPathAsync(&HSTRING::from(p.as_os_str()))?.join()?;
    let name = HSTRING::from(p.file_name().unwrap_or_default());
    unsafe {
        let i = windows::core::factory::<DataTransferManager, IDataTransferManagerInterop>()?;
        let m: DataTransferManager = i.GetForWindow(h)?;
        let f = windows::core::AgileReference::new(&f)?;
        m.DataRequested(&windows::Foundation::TypedEventHandler::new(move |_, a: windows::core::Ref<DataRequestedEventArgs>| {
            let d = a.ok()?.Request()?.Data()?;
            d.Properties()?.SetTitle(&name)?;
            let v: windows_collections::IVectorView<IStorageItem> = vec![Some(f.resolve()?.cast::<IStorageItem>()?)].into();
            d.SetStorageItemsReadOnly(&v)
        }))?;
        i.ShowShareUIForWindow(h)
    }
}
#[derive(Clone, Debug)] pub struct Line { pub text: String, pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
/// Текст на картинке; рамки строк — в долях её размера.
pub fn ocr(i: &Img) -> Result<Vec<Line>> {
        use windows::Graphics::Imaging::*;
        use windows::Media::Ocr::*;
        use windows::Storage::Streams::*;
        let e = OcrEngine::TryCreateFromUserProfileLanguages()?;
        let d = DataWriter::new()?; d.WriteBytes(&i.px)?;
        let b = SoftwareBitmap::CreateCopyFromBuffer(&d.DetachBuffer()?, BitmapPixelFormat::Bgra8, i.w as i32, i.h as i32)?;
        let mut o = vec![];
        for l in e.RecognizeAsync(&b)?.join()?.Lines()? {
            let (mut a, mut c) = ((f32::MAX, f32::MAX), (0f32, 0f32));
            for k in l.Words()? { let r = k.BoundingRect()?; a = (a.0.min(r.X), a.1.min(r.Y)); c = (c.0.max(r.X + r.Width), c.1.max(r.Y + r.Height)); }
            o.push(Line { text: l.Text()?.to_string(), x: a.0 / i.w as f32, y: a.1 / i.h as f32, w: (c.0 - a.0) / i.w as f32, h: (c.1 - a.1) / i.h as f32 });
        }
        Ok(o)
}
