fn main() {
    let name = std::env::var("CARGO_PKG_NAME").unwrap();
    println!("cargo:rerun-if-changed=app.ico");
    let mut r = winresource::WindowsResource::new();
    r.set_icon_with_id("app.ico", "1").set_language(0x0419);
    r.set("FileDescription", match name.as_str() { "taskmgr" => "Диспетчер задач", "start" => "Пуск и поиск", "explorer" => "Проводник", "notepad" => "Блокнот", "photos" => "Фотографии", "snip" => "Ножницы", "clip" => "Буфер обмена", "bar" => "Панель задач", _ => "Ржавчина: замена программ Windows" }).set("ProductName", "RustWin");
    r.set_manifest(r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
<compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application></compatibility>
<application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings><dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness><longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware></windowsSettings></application>
<dependency><dependentAssembly><assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/></dependentAssembly></dependency>
</assembly>"#);
    r.compile().unwrap();
    if name == "switcher" { for f in ["TaskManager", "Start", "Explorer", "Notepad", "Photos", "Snip", "Clip", "Bar"] { println!("cargo:rerun-if-changed=../../dist/Rust{f}.exe"); } }
}
