# Builds the headless sim and packs it for another 64-bit Windows computer.
#   powershell -ExecutionPolicy Bypass -File scripts\package_sim.ps1
# Makes dist\LittleNeedsSim\ and dist\LittleNeedsSim.zip. Results in dist\LittleNeedsSim\runs are kept, never packed.
# Close every sim window started from dist first.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$dist = Join-Path $root 'dist'
$final = Join-Path $dist 'LittleNeedsSim'
$stage = Join-Path $dist '_stage'
$out = Join-Path $stage 'LittleNeedsSim'
$zip = Join-Path $dist 'LittleNeedsSim.zip'

Push-Location $root
try {
    cargo build --workspace --release --example chain
    if ($LASTEXITCODE -ne 0) { throw 'The build failed.' }
} finally { Pop-Location }

# Microsoft's C runtime, from the newest Visual Studio on this computer (copying it next to a program is allowed).
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$vs = & $vswhere -latest -products * -property installationPath
$dll = Get-ChildItem "$vs\VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT\vcruntime140.dll" |
    Sort-Object { $_.VersionInfo.FileVersionRaw } | Select-Object -Last 1
if (-not $dll) { throw 'vcruntime140.dll was not found in Visual Studio.' }

if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force (Join-Path $out 'assets') | Out-Null
Copy-Item (Join-Path $root 'target\release\examples\chain.exe') (Join-Path $out 'sim_chain.exe')
Copy-Item $dll.FullName $out
Copy-Item (Join-Path $PSScriptRoot 'package\*') $out
foreach ($d in 'chains', 'scenarios', 'searches') { Copy-Item (Join-Path $root "crates\sim\$d") $out -Recurse }
Copy-Item (Join-Path $root 'crates\sim\assets\species') (Join-Path $out 'assets') -Recurse

if (Test-Path $zip) { Remove-Item $zip }
Compress-Archive -Path $out -DestinationPath $zip

New-Item -ItemType Directory -Force $final | Out-Null
Get-ChildItem $final | Where-Object Name -ne 'runs' | Remove-Item -Recurse -Force
Get-ChildItem $out | Copy-Item -Destination $final -Recurse
Remove-Item $stage -Recurse -Force
Get-Item $zip | Select-Object FullName, Length
