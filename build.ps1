# Windows x64, Rust GNU 1.90+, MinGW binutils (as, dlltool, strip, windres).
$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
# Limit child processes, including LLVM code generation, to two available CPUs.
$process = [Diagnostics.Process]::GetCurrentProcess()
$oldMask = $process.ProcessorAffinity.ToInt64()
$oldPriority = $process.PriorityClass
$oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
try {
    $lowest = $oldMask -band (-$oldMask)
    $rest = $oldMask -bxor $lowest
    $process.ProcessorAffinity = [IntPtr]($lowest -bor ($rest -band (-$rest)))
    $process.PriorityClass = 'BelowNormal'
New-Item -ItemType Directory -Force .tools,.tools/wix | Out-Null
if(Test-Path .tools/cargo/bin/rustc.exe){
    $env:CARGO_HOME="$PWD\.tools\cargo"
    $env:RUSTUP_HOME="$PWD\.tools\rustup"
    $env:Path="$env:CARGO_HOME\bin;$PWD\.tools\mingw64\bin;$env:Path"
}
function Get-VerifiedArchive($Url,$File,$Hash) {
    if(!(Test-Path $File)){curl.exe -fsSL $Url -o $File}
    if((Get-FileHash $File).Hash -ne $Hash){throw "Invalid archive $File"}
}
Get-VerifiedArchive 'https://github.com/wixtoolset/wix3/releases/download/wix3141rtm/wix314-binaries.zip' '.tools/wix.zip' '6AC824E1642D6F7277D0ED7EA09411A508F6116BA6FAE0AA5F2C7DAA2FF43D31'
Get-VerifiedArchive 'https://files.pythonhosted.org/packages/c0/4c/deb0861f7da9696f8a255f1731bb73e9412cca29c4b3888a3fcb2a930a59/vosk-0.3.45-py3-none-win_amd64.whl' '.tools/vosk.zip' '6994DDC68556C7E5730C3B6F6BAD13320E3519B13CE3ED2AA25A86724E7C10AC'
if(!(Test-Path .tools/wix/light.exe)){tar.exe -xf .tools/wix.zip -C .tools/wix}
tar.exe -xf .tools/vosk.zip -C .tools 'vosk/*.dll'
if($LASTEXITCODE){throw "Vosk extraction failed"}
windres.exe --preprocessor=more.com -i icon.rc -o icon.o
if($LASTEXITCODE){throw "windres failed"}
$env:CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/build"
cargo build --locked --release
if($LASTEXITCODE){throw "cargo failed"}
New-Item -ItemType Directory -Force target/package | Out-Null
Copy-Item target/release/upgrade.exe AveRec-Update.exe -Force
Get-ChildItem .tools/vosk/*.dll | ForEach-Object {
    strip.exe --strip-debug $_.FullName
    Copy-Item $_.FullName target/package -Force
}
.tools/wix/candle.exe -nologo setup.wxs
if($LASTEXITCODE){throw "candle failed"}
.tools/wix/light.exe -nologo -ext WixUIExtension -cultures:ru-ru -sval -out AveRec-Setup.msi setup.wixobj
if($LASTEXITCODE){throw "light failed"}
Get-Item AveRec-Setup.msi

} finally {
    $process.ProcessorAffinity = [IntPtr]$oldMask
    $process.PriorityClass = $oldPriority
    $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
}
