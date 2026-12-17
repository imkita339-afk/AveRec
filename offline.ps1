# Run after build.ps1. Bundle only the two verified ZIPs, never the user's model directory.
$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
$proc=[Diagnostics.Process]::GetCurrentProcess()
$priority=$proc.PriorityClass
try {
$proc.PriorityClass='BelowNormal'
$assets=@{
    'vosk-model-small-ru-0.22'='961D5FF98A17F4AA6DE69864D0AA71FA5BAC682301D2B5D17A3F24C5C99A46D4'
    'vosk-model-spk-0.4'='A74D8F51144484813E16AF689BB0F916B7A111E2347F467C4933C1166097B5A7'
}
$base=Join-Path $PWD (".tools\offline-"+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory "$base\offline" | Out-Null
foreach($name in $assets.Keys){
    $zip=".tools\$name.zip"
    if(!(Test-Path $zip)){curl.exe -fsSL "https://raw.githubusercontent.com/imkita339-afk/AveRec/models-v1/$name.zip" -o $zip}
    if((Get-FileHash $zip).Hash -ne $assets[$name]){throw "Invalid archive $name"}
    tar.exe -xf $zip -C "$base\offline"
    if($LASTEXITCODE){throw 'Extraction failed'}
}
$script:counter=0
$refs=[Text.StringBuilder]::new()
function Write-ModelDirectory([IO.DirectoryInfo]$folder){
    $script:counter++
    $id="Offline$script:counter"
    $guid=[guid]::NewGuid()
    $xml="<Directory Id='$id' Name='$($folder.Name)'>"
    $xml+="<Component Id='$id' Guid='$guid' Win64='yes'><RegistryValue Root='HKCU' Key='Software\AveRec\Offline' Name='$id' Value='1' Type='integer' KeyPath='yes'/>"
    foreach($file in $folder.GetFiles()){
        $script:counter++
        $source=[Security.SecurityElement]::Escape($file.FullName)
        $xml+="<File Id='Model$script:counter' Source='$source'/>"
    }
    $xml+="<RemoveFolder Id='$id' On='uninstall'/></Component>"
    [void]$refs.Append("<ComponentRef Id='$id'/>")
    foreach($sub in $folder.GetDirectories()){$xml+=Write-ModelDirectory $sub}
    return $xml+'</Directory>'
}
$dirs=Write-ModelDirectory (Get-Item "$base\offline")
$wxs=(Get-Content setup.wxs -Raw)
$wxs=$wxs.Replace('<Directory Id="INSTALLDIR" Name="bin">','<Directory Id="INSTALLDIR" Name="bin">'+$dirs).Replace('</Feature>',$refs.ToString()+'</Feature>').Replace('CompressionLevel="high"','CompressionLevel="mszip"').Replace('welcome.rtf','offline.rtf')
[IO.File]::WriteAllText("$base\offline.wxs",$wxs)
.tools/wix/candle.exe -nologo -out "$base\offline.wixobj" "$base\offline.wxs"
if($LASTEXITCODE){throw 'Offline MSI compiler failed'}
.tools/wix/light.exe -nologo -ext WixUIExtension -cultures:ru-ru -sval -spdb -out AveRec-Offline-RU.msi "$base\offline.wixobj"
if($LASTEXITCODE){throw 'Offline MSI linker failed'}
Get-Item AveRec-Offline-RU.msi
} finally {$proc.PriorityClass=$priority}
