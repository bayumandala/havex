param(
    [Parameter(Mandatory = $false)]
    [string]$HavexExe = ""
)

$ErrorActionPreference = "Stop"

if ([string]::IsNullOrWhiteSpace($HavexExe)) {
    $candidates = @(
        (Join-Path $PSScriptRoot "..\target\release\havex-app.exe"),
        (Join-Path $PSScriptRoot "..\target\debug\havex-app.exe"),
        (Join-Path $PSScriptRoot "havex-app.exe")
    )
    foreach ($c in $candidates) {
        if (Test-Path -LiteralPath $c) {
            $HavexExe = (Resolve-Path -LiteralPath $c).Path
            break
        }
    }
}

if ([string]::IsNullOrWhiteSpace($HavexExe) -or -not (Test-Path -LiteralPath $HavexExe)) {
    Write-Error "havex-app.exe not found. Pass -HavexExe 'C:\path\to\havex-app.exe' or build with cargo build --release -p havex-app."
    exit 1
}

$HavexExe = (Resolve-Path -LiteralPath $HavexExe).Path

# Register per-user .havex file association (no admin privileges required).
New-Item -Path "HKCU:\Software\Classes\.havex" -Force | Out-Null
Set-ItemProperty -Path "HKCU:\Software\Classes\.havex" -Name "(Default)" -Value "Havex.Project"

New-Item -Path "HKCU:\Software\Classes\Havex.Project" -Force | Out-Null
Set-ItemProperty -Path "HKCU:\Software\Classes\Havex.Project" -Name "(Default)" -Value "Havex Project Launcher"

New-Item -Path "HKCU:\Software\Classes\Havex.Project\DefaultIcon" -Force | Out-Null
Set-ItemProperty -Path "HKCU:\Software\Classes\Havex.Project\DefaultIcon" -Name "(Default)" -Value "`"$HavexExe`",0"

New-Item -Path "HKCU:\Software\Classes\Havex.Project\shell\open\command" -Force | Out-Null
Set-ItemProperty -Path "HKCU:\Software\Classes\Havex.Project\shell\open\command" -Name "(Default)" -Value "`"$HavexExe`" `"%1`""

Write-Host "Registered .havex launcher -> $HavexExe"
