param([switch]$Init, [string[]]$Previous = @())
$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
$dir=Join-Path $env:LOCALAPPDATA 'AveRecSigning'
$file=Join-Path $dir 'release.dpapi'
if($Init){
    if((Test-Path update.pub) -or (Test-Path $file)){throw 'Key already exists'}
    New-Item -ItemType Directory -Force $dir | Out-Null
    $key=node -e "console.log(require('crypto').generateKeyPairSync('ed25519').privateKey.export({type:'pkcs8',format:'der'}).toString('base64'))"
    if($LASTEXITCODE){throw 'Node.js failed'}
    ConvertTo-SecureString $key -AsPlainText -Force | ConvertFrom-SecureString | Set-Content $file
    $key | node release.cjs --init
}else{
    $secret=Get-Content $file | ConvertTo-SecureString
    [Net.NetworkCredential]::new('', $secret).Password | node release.cjs @Previous
}
if($LASTEXITCODE){throw 'Signing failed'}
