# Собирает все программы и «Ржавчину» в dist, рядом кладёт список версий для обновлений.
#   ./build.ps1            всё
#   ./build.ps1 -Only snip одна программа и «Ржавчина»
param([string[]]$Only, [switch]$AppsOnly)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$apps = [ordered]@{ taskmgr = 'RustTaskManager'; start = 'RustStart'; explorer = 'RustExplorer'; notepad = 'RustNotepad'; photos = 'RustPhotos'; snip = 'RustSnip'; clip = 'RustClip'; bar = 'RustBar' }
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$HOME\.cargo" }
$out = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$PSScriptRoot\target" }
# Пути этого компьютера в программы не попадают.
$env:CARGO_ENCODED_RUSTFLAGS = @("--remap-path-prefix=$cargo=cargo", "--remap-path-prefix=$PSScriptRoot=rustwin") -join [char]0x1f
New-Item -ItemType Directory -Force dist | Out-Null
$need = if ($Only) { $Only } else { @($apps.Keys) }
$p = $need | ForEach-Object { '-p'; $_ }
cargo build --release @p; if ($LASTEXITCODE) { exit 1 }
foreach ($a in $need) { Copy-Item "$out\release\$a.exe" "dist\$($apps[$a]).exe" -Force }
if ($AppsOnly) { exit 0 }
cargo build --release -p switcher; if ($LASTEXITCODE) { exit 1 }
Copy-Item "$out\release\switcher.exe" dist\RustWin.exe -Force
$news = @{}; if (Test-Path news.txt) { foreach ($l in Get-Content news.txt -Encoding UTF8) { $k, $v = $l -split "`t", 2; $news[$k] = $v } }
$t = foreach ($f in @($apps.Values) + 'RustWin') {
    $i = Get-Item "dist\$f.exe"; $v = $i.VersionInfo
    "$f.exe", "$($v.FileMajorPart).$($v.FileMinorPart).$($v.FileBuildPart)", $i.Length, (Get-FileHash $i).Hash.ToLower(), $news[$f] -join "`t"
}
[IO.File]::WriteAllText("$PSScriptRoot\dist\update.txt", ($t -join "`n") + "`n")
$t
