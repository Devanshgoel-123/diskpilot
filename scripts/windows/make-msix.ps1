# Builds the Microsoft Store package (.msix) of DiskPilot from a built
# diskpilot.exe. The Store re-signs it after certification, so it is not
# signed here; it cannot be installed by double-clicking until then.
#
#   pwsh scripts/windows/make-msix.ps1 -Exe path\to\diskpilot.exe -Arch x64 `
#     -Version 0.6.9 -Out out\DiskPilot-Store-x64.msix
#
# Identity: from Partner Center (Product management > Product identity), as
# the environment variables MSIX_IDENTITY_NAME, MSIX_PUBLISHER and
# MSIX_PUBLISHER_DISPLAY_NAME. Without them a placeholder identity is used,
# which builds and validates the package but cannot be submitted.
param(
  [Parameter(Mandatory)] [string] $Exe,
  [Parameter(Mandatory)] [ValidateSet("x64", "arm64")] [string] $Arch,
  [Parameter(Mandatory)] [string] $Version,
  [Parameter(Mandatory)] [string] $Out
)
$ErrorActionPreference = "Stop"
$root = Resolve-Path "$PSScriptRoot/../.."
$msix = Join-Path $root "src-tauri/windows/msix"

# The Store wants four numbers and the last one 0: 0.6.9 -> 0.6.9.0.
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "Version must look like 1.2.3, not '$Version'." }
$packageVersion = "$Version.0"

$name = if ($env:MSIX_IDENTITY_NAME) { $env:MSIX_IDENTITY_NAME } else { "DiskPilot.Placeholder" }
$publisher = if ($env:MSIX_PUBLISHER) { $env:MSIX_PUBLISHER } else { "CN=DiskPilot Placeholder" }
$display = if ($env:MSIX_PUBLISHER_DISPLAY_NAME) { $env:MSIX_PUBLISHER_DISPLAY_NAME } else { "DiskPilot contributors" }
if (-not $env:MSIX_PUBLISHER) {
  Write-Host "::notice::No Store identity set: the package uses a placeholder and cannot be submitted."
}

$layout = Join-Path ([IO.Path]::GetTempPath()) "diskpilot-msix-$Arch"
if (Test-Path $layout) { Remove-Item -Recurse -Force $layout }
New-Item -ItemType Directory -Force -Path (Join-Path $layout "Assets") | Out-Null
Copy-Item $Exe (Join-Path $layout "diskpilot.exe")
Copy-Item (Join-Path $msix "Assets/*") (Join-Path $layout "Assets")

$esc = { param($s) [Security.SecurityElement]::Escape($s) }
(Get-Content -Raw (Join-Path $msix "AppxManifest.xml")).
  Replace("{{IDENTITY_NAME}}", (& $esc $name)).
  Replace("{{PUBLISHER}}", (& $esc $publisher)).
  Replace("{{PUBLISHER_DISPLAY_NAME}}", (& $esc $display)).
  Replace("{{VERSION}}", $packageVersion).
  Replace("{{ARCH}}", $Arch) |
  Set-Content -Encoding utf8 (Join-Path $layout "AppxManifest.xml")

# makeappx comes with the Windows SDK; take the newest.
$makeappx = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\makeappx.exe" |
  Sort-Object FullName | Select-Object -Last 1
if (-not $makeappx) { throw "makeappx.exe not found: install the Windows SDK." }

New-Item -ItemType Directory -Force -Path (Split-Path $Out) | Out-Null
& $makeappx.FullName pack /d $layout /p $Out /o /h SHA256
if ($LASTEXITCODE -ne 0) { throw "makeappx failed ($LASTEXITCODE)." }
Write-Host "Built $Out ($packageVersion, $Arch, $name)"
