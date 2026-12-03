<#
.SYNOPSIS
    Provision the pinned M68000 assembler used by CPU performance tests.

.DESCRIPTION
    Installs the Attackwave m68k-asm executable and MIT license under
    tools/m68k-asm/<platform>/. It keeps an existing installation when both
    files are present and the executable matches the manifest hash. When it
    needs to install, it checks the pinned release's versioned directory before
    downloading and verifying the pinned archive. Each run checks the installed
    executable's SHA-256 before reporting its version. Download and extraction
    files are disposable under .agent/tmp/.

.EXAMPLE
    ./tools/bootstrap/bootstrap_assembler.ps1
    Provision the assembler for the current x86-64 host.
#>

[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$ManifestPath = Join-Path $PSScriptRoot 'assembler-manifest.json'
$Manifest = Get-Content -LiteralPath $ManifestPath -Raw | ConvertFrom-Json
$Release = $Manifest.release
$Architecture = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
if ($Architecture -ne [System.Runtime.InteropServices.Architecture]::X64) {
    throw "Unsupported assembler host architecture: $Architecture (x86-64 required)"
}

$InstalledExecutableName = 'm68k-asm'
if ($IsWindows -or $env:OS -eq 'Windows_NT') {
    $Platform = 'x86_64-pc-windows-msvc'
    $InstalledExecutableName = 'm68k-asm.exe'
} elseif ($IsLinux) {
    $Platform = 'x86_64-unknown-linux-gnu'
} elseif ($IsMacOS) {
    $Platform = 'x86_64-apple-darwin'
} else {
    throw 'Unsupported assembler host operating system'
}

$PlatformManifest = $Manifest.platforms.PSObject.Properties[$Platform].Value
if ($Release -cnotmatch '^v[0-9]+\.[0-9]+\.[0-9]+$' -or -not $PlatformManifest) {
    throw "Assembler manifest requires a stable release and platform data: $Platform"
}
$ArchiveStem = $PlatformManifest.archive_stem
$ArchiveExtension = $PlatformManifest.archive_extension
$ArchiveExecutableName = $PlatformManifest.executable_name
$ArchiveHash = $PlatformManifest.archive_sha256
$ExecutableHash = $PlatformManifest.executable_sha256
if (-not $ArchiveStem -or -not $ArchiveExtension -or -not $ArchiveExecutableName -or
    -not $ArchiveHash -or -not $ExecutableHash -or
    $ArchiveHash.Length -ne 64 -or $ExecutableHash.Length -ne 64) {
    throw "Assembler manifest contains invalid platform data: $Platform"
}

$InstallDir = Join-Path $RepoRoot "tools/m68k-asm/$Platform"
$InstalledExecutable = Join-Path $InstallDir $InstalledExecutableName
$InstalledLicense = Join-Path $InstallDir 'LICENSE'

function Test-PinnedAssembler([string]$Executable, [string]$License) {
    if (-not (Test-Path -LiteralPath $Executable -PathType Leaf) -or
        -not (Test-Path -LiteralPath $License -PathType Leaf)) {
        return $false
    }
    return (Get-FileHash -LiteralPath $Executable -Algorithm SHA256).Hash -ieq $ExecutableHash
}

function Show-InstalledAssembler {
    $Version = (& $InstalledExecutable --version | Out-String).Trim()
    if ($LASTEXITCODE -ne 0) {
        throw "Could not read assembler version: $InstalledExecutable"
    }
    if ($Version -cne "m68k-asm $($Release.Substring(1))") {
        throw "Assembler version mismatch for release ${Release}: $Version"
    }
    Write-Host "Assembler ready: $InstalledExecutable ($Version)"
}

function Install-AssemblerFiles([string]$Executable, [string]$License) {
    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    Copy-Item -LiteralPath $Executable -Destination $InstalledExecutable -Force
    Copy-Item -LiteralPath $License -Destination $InstalledLicense -Force
    if ($ArchiveExtension -ne '.zip') {
        & chmod +x $InstalledExecutable
        if ($LASTEXITCODE -ne 0) { throw "Could not mark assembler executable: $InstalledExecutable" }
    }
    if (-not (Test-PinnedAssembler $InstalledExecutable $InstalledLicense)) {
        throw "Assembler installation failed verification: $InstallDir"
    }
    Show-InstalledAssembler
}

if (Test-PinnedAssembler $InstalledExecutable $InstalledLicense) {
    Show-InstalledAssembler
    exit 0
}

$LegacyDir = Join-Path $RepoRoot "tools/m68k-asm/$Release/$Platform"
$LegacyExecutable = Join-Path $LegacyDir $ArchiveExecutableName
$LegacyLicense = Join-Path $LegacyDir 'LICENSE'
if (Test-PinnedAssembler $LegacyExecutable $LegacyLicense) {
    Install-AssemblerFiles $LegacyExecutable $LegacyLicense
    exit 0
}

$ArchiveName = "$ArchiveStem$ArchiveExtension"
$Url = "https://github.com/Attackwave/m68k/releases/download/$Release/$ArchiveName"
$WorkDir = Join-Path $RepoRoot ".agent/tmp/bootstrap_assembler/$([guid]::NewGuid().ToString('N'))"
$ArchivePath = Join-Path $WorkDir $ArchiveName
$ExtractDir = Join-Path $WorkDir 'extract'
New-Item -ItemType Directory -Force -Path $ExtractDir | Out-Null
try {
    Invoke-WebRequest -Uri $Url -OutFile $ArchivePath
    $DownloadedHash = (Get-FileHash -LiteralPath $ArchivePath -Algorithm SHA256).Hash
    if ($DownloadedHash -ine $ArchiveHash) {
        throw "Assembler archive SHA-256 mismatch: $ArchiveName"
    }

    if ($ArchiveExtension -eq '.zip') {
        Expand-Archive -LiteralPath $ArchivePath -DestinationPath $ExtractDir
    } else {
        & tar -xzf $ArchivePath -C $ExtractDir
        if ($LASTEXITCODE -ne 0) { throw "Assembler archive extraction failed: $ArchiveName" }
    }

    $ExtractedDir = Join-Path $ExtractDir $ArchiveStem
    $ExtractedExecutable = Join-Path $ExtractedDir $ArchiveExecutableName
    $ExtractedLicense = Join-Path $ExtractedDir 'LICENSE'
    if (-not (Test-Path -LiteralPath $ExtractedExecutable -PathType Leaf) -or
        -not (Test-Path -LiteralPath $ExtractedLicense -PathType Leaf)) {
        throw "Assembler archive is incomplete: $ArchiveName"
    }
    $ExtractedHash = (Get-FileHash -LiteralPath $ExtractedExecutable -Algorithm SHA256).Hash
    if ($ExtractedHash -ine $ExecutableHash) {
        throw "Assembler executable SHA-256 mismatch: $ArchiveName"
    }

    Install-AssemblerFiles $ExtractedExecutable $ExtractedLicense
} finally {
    $ResolvedRepo = [IO.Path]::GetFullPath($RepoRoot).TrimEnd([IO.Path]::DirectorySeparatorChar)
    $ResolvedWork = [IO.Path]::GetFullPath($WorkDir)
    $ExpectedPrefix = $ResolvedRepo + [IO.Path]::DirectorySeparatorChar + '.agent' + [IO.Path]::DirectorySeparatorChar + 'tmp' + [IO.Path]::DirectorySeparatorChar
    if ($ResolvedWork.StartsWith($ExpectedPrefix, [StringComparison]::OrdinalIgnoreCase) -and (Test-Path -LiteralPath $WorkDir)) {
        Remove-Item -LiteralPath $WorkDir -Recurse -Force
    }
}
