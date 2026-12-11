$env:Path = "$env:USERPROFILE\.cargo\bin;" + $env:Path
Set-Location (Join-Path $PSScriptRoot "..\crates\testbed")
trunk serve --release --open
