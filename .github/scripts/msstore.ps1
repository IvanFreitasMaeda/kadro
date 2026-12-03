# Monta o pacote MSIX da Microsoft Store a partir de um Kadro já compilado com
# `--features store`. Sai sem assinatura: a própria Store assina o pacote.
#   .github/scripts/msstore.ps1 <kadro.exe> <saída.msix>
param(
  [Parameter(Mandatory)] [string] $Exe,
  [Parameter(Mandatory)] [string] $Out
)
$ErrorActionPreference = 'Stop'

# A Store quer a versão com 4 partes e a última em 0 (1.2.3 -> 1.2.3.0).
$version = (Get-Content src-tauri/tauri.conf.json -Raw | ConvertFrom-Json).version
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw "Versão '$version' não serve para a Store (use x.y.z)." }

$stage = Join-Path $env:RUNNER_TEMP 'msstore'
Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory $stage | Out-Null
Copy-Item $Exe (Join-Path $stage 'Kadro.exe')
Copy-Item packaging/msstore/Assets (Join-Path $stage 'Assets') -Recurse

$manifest = Get-Content packaging/msstore/AppxManifest.xml -Raw
$manifest = $manifest -replace 'Version="0\.0\.0\.0"', "Version=""$version.0"""
if ($manifest -match 'PREENCHER') {
  Write-Output "::warning::packaging/msstore/AppxManifest.xml ainda não tem a identidade do Partner Center; este pacote serve para testar o build, não para enviar à Store."
}
Set-Content (Join-Path $stage 'AppxManifest.xml') $manifest -Encoding utf8

# makeappx vem com o Windows SDK dos runners do GitHub.
$makeappx = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\makeappx.exe" |
  Sort-Object FullName -Descending | Select-Object -First 1
if (-not $makeappx) { throw 'makeappx.exe não encontrado (Windows SDK).' }

New-Item -ItemType Directory (Split-Path $Out) -Force | Out-Null
& $makeappx.FullName pack /d $stage /p $Out /o
if ($LASTEXITCODE -ne 0) { throw "makeappx falhou ($LASTEXITCODE)." }
Get-Item $Out | Format-Table Name, Length
