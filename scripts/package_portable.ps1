<#
.SYNOPSIS
    Package Havex v0.1.0 as a self-contained Windows Portable Offline bundle.
.DESCRIPTION
    Builds (unless -SkipBuild is passed) `havex-app.exe` and `havex-cli.exe` in release mode
    and stages them into a portable folder along with minimal offline configuration and usage guide.
    Never copies any mine data from `test_data/` (DEC-004).
#>
[CmdletBinding()]
param(
    [string]$OutDir = "dist\havex-v0.1.0-windows-portable",
    [switch]$SkipBuild,
    [switch]$CreateZip
)

$ErrorActionPreference = "Stop"

$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
Push-Location $RepoRoot
try {
    if (-not $SkipBuild) {
        Write-Host "[Havex] Building release binaries (havex-app, havex-cli)..." -ForegroundColor Cyan
        cargo build --release -p havex-app -p havex-cli
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build --release failed with exit code $LASTEXITCODE"
        }
    }

    $AppExe = Join-Path $RepoRoot "target\release\havex-app.exe"
    $CliExe = Join-Path $RepoRoot "target\release\havex-cli.exe"

    if (-not (Test-Path $AppExe)) {
        throw "Missing release binary: $AppExe"
    }
    if (-not (Test-Path $CliExe)) {
        throw "Missing release binary: $CliExe"
    }

    $StageDir = if ([System.IO.Path]::IsPathRooted($OutDir)) {
        $OutDir
    } else {
        Join-Path $RepoRoot $OutDir
    }

    if (Test-Path $StageDir) {
        Remove-Item -Recurse -Force $StageDir
    }
    New-Item -ItemType Directory -Path $StageDir | Out-Null

    Copy-Item -Path $AppExe -Destination (Join-Path $StageDir "havex-app.exe")
    Copy-Item -Path $CliExe -Destination (Join-Path $StageDir "havex-cli.exe")

    # Write minimal offline default config reference
    $DefaultsJson = @'
{
  "version": "0.1.0",
  "mode": "offline_portable",
  "sanitize_defaults": {
    "snap_tolerance_m": 0.001,
    "z_aggregation": "average",
    "z_conflict_threshold_m": 0.05,
    "breakline_z_warning_threshold_m": 0.10,
    "bulge_chord_error_m": 0.05,
    "min_triangle_area_m2": 1e-10
  },
  "contour_defaults": {
    "minor_interval_m": 5.0,
    "major_interval_m": 25.0
  },
  "batch_section_defaults": {
    "interval_m": 50.0,
    "left_width_m": 100.0,
    "right_width_m": 100.0
  }
}
'@
    Set-Content -Path (Join-Path $StageDir "havex_defaults.json") -Value $DefaultsJson -Encoding UTF8

    # Write concise offline usage guide
    $ReadmeText = @'
========================================================================
HAVEX v0.1.0 — Windows Portable Offline Bundle
Lightweight 3D Mining Spatial Engine (Open-Pit Coal QA/QC & Volume)
========================================================================

CONTENTS
--------
- havex-app.exe        : Desktop 3D GUI (wgpu DX12/Vulkan + egui)
- havex-cli.exe        : Headless CLI for batch processing & QA/QC
- havex_defaults.json  : Reference default engineering parameters
- README_PORTABLE.txt  : This offline usage guide

REQUIREMENTS
------------
- Windows 10 / 11 (64-bit)
- GPU supporting DirectX 12 or Vulkan (tested target: NVIDIA RTX A2000 8 GB)
- No installer, no Rust toolchain, and no internet connection required.

QUICK START (DESKTOP GUI)
-------------------------
1. Double-click `havex-app.exe`.
2. Import survey/surface files via "Import Surface..." (DXF ASCII R12-2018,
   CSV, or mining `.dat`) and optional clipping polygons via "Import Boundary...".
3. Inspect import QA/QC warnings in the "Diagnostics" tab; click "Zoom" on any
   located issue to focus the 3D camera directly on its exact UTM coordinate.
4. Use "Volume & SR" to compute Exact TIN-to-TIN Cut/Fill, Multi-Seam Stripping
   Ratio (BCM/ton, CoT, uncovered area), and Overdig/Underdig (+/- tolerance).
5. Draw a section line/polyline in "Viewport 3D" for instant 1:1 / VE 2D
   inspection in "Cross-Section 2D", or generate regular station sections in
   "Batch Section".
6. Use "Save Project..." / "Open Project..." to persist/restore `.havex/`
   project folders (compressed `.hvxbin` + `project.json` + diagnostics).
7. Use the "Export" menu for DXF (TIN 3DFACE, Contours, Cross-Section 2D/3D)
   and CSV reports (Volume, Multi-Seam SR, Overdig, Section points).

QUICK START (HEADLESS CLI)
--------------------------
Run from PowerShell or Command Prompt inside this folder:
  .\havex-cli.exe --help
  .\havex-cli.exe inspect <file.dxf> --list-boundaries
  .\havex-cli.exe build-tin <file.dxf> --out-dxf surface.dxf
  .\havex-cli.exe volume --top topo.dxf --bottom base.dxf --out-csv vol.csv
  .\havex-cli.exe sr --topo topo.dxf --pit-base base.dxf --seam S1:r.dxf:f.dxf:1.30:1.0:0.3 --out-csv sr.csv
  .\havex-cli.exe section --surface topo.dxf --baseline 0,0;200,0 --interval 50 --width 100 --out-dxf sec.dxf
  .\havex-cli.exe export tin-dxf --project my.havex --layer surf_001 --out tin.dxf

NOTES
-----
- All spatial coordinates (Easting, Northing, RL/Z) and volume/section
  computations run in full IEEE-754 f64 precision.
- Never place confidential mine datasets inside shared release folders.
'@
    Set-Content -Path (Join-Path $StageDir "README_PORTABLE.txt") -Value $ReadmeText -Encoding UTF8

    # Guardrail verification (DEC-004): ensure no test_data leaked into portable bundle
    if (Test-Path (Join-Path $StageDir "test_data")) {
        throw "Packaging guardrail violation: test_data must never be bundled."
    }

    Write-Host "[Havex] Portable bundle staged at: $StageDir" -ForegroundColor Green
    Get-ChildItem -Path $StageDir | Select-Object Name, Length | Format-Table -AutoSize

    if ($CreateZip) {
        $ZipPath = "$StageDir.zip"
        if (Test-Path $ZipPath) {
            Remove-Item -Force $ZipPath
        }
        Compress-Archive -Path (Join-Path $StageDir "*") -DestinationPath $ZipPath -CompressionLevel Optimal
        Write-Host "[Havex] Portable ZIP created at: $ZipPath" -ForegroundColor Green
    }
}
finally {
    Pop-Location
}
