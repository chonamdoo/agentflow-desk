<#
.SYNOPSIS
    Builds and stages a self-contained Windows portable bundle (and optional MSI/EXE installer)
    for AgentFlow Desk GPUI.

.DESCRIPTION
    Mirrors experiments/desk-gpui/scripts/bundle-macos-app.sh for Windows x64/ARM64:
      1. Builds the release `desk-gpui.exe` and `af-desk-server.exe` binaries via Cargo.
      2. Optionally builds the web UI when missing and pnpm is available.
      3. Stages a self-contained portable directory containing:
           - desk-gpui.exe
           - bin\af-desk-server.exe
           - bin\af.exe (optional, copied when located)
           - drizzle\ (SQLite migrations)
           - web\ (static web UI assets, when present)
      4. Packages the portable directory into a `.zip` archive.
      5. Optionally builds an `.msi` installer via WiX Toolset (`wix`) or an `.exe` installer
         via Inno Setup (`iscc`) when either tool is installed on PATH.

.PREREQUISITES
    - Windows 10/11 (PowerShell 5.1+ or PowerShell 7+)
    - Rust MSVC toolchain (`cargo`, Visual Studio Build Tools with C++ & Windows SDK)
    - Optional: `pnpm` (only if `app\apps\web\dist` is not built yet)
    - Optional: WiX Toolset v4+ (`wix`) for `.msi` output, or Inno Setup 6 (`iscc`) for `.exe` installer

.EXAMPLE
    pwsh -File experiments/desk-gpui/scripts/bundle-windows-app.ps1
    pwsh -File experiments/desk-gpui/scripts/bundle-windows-app.ps1 -SkipBuild -SkipInstaller
    pwsh -File experiments/desk-gpui/scripts/bundle-windows-app.ps1 -AfExe "C:\tools\af.exe"
#>

[CmdletBinding()]
param(
    [switch]$SkipBuild,
    [switch]$SkipInstaller,
    [string]$AfExe = "",
    [string]$OutDir = "",
    [string]$Version = "0.2.0"
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

function Resolve-PrimaryRepoRoot {
    param([string]$RepoRoot)
    if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
        return ""
    }
    try {
        $commonDir = (& git -C $RepoRoot rev-parse --git-common-dir 2>$null | Select-Object -First 1)
        if ([string]::IsNullOrWhiteSpace($commonDir)) {
            return ""
        }
        $commonAbs = if ([System.IO.Path]::IsPathRooted($commonDir)) {
            $commonDir
        } else {
            Join-Path $RepoRoot $commonDir
        }
        $candidate = Split-Path -Parent (Resolve-Path $commonAbs).Path
        if ($candidate -and ($candidate -ne $RepoRoot)) {
            return $candidate
        }
    } catch {
        return ""
    }
    return ""
}

function Resolve-ArchTag {
    $arch = $env:PROCESSOR_ARCHITECTURE
    if ($arch -eq "ARM64") {
        return "arm64"
    }
    return "x64"
}

function Invoke-CheckedCommand {
    param(
        [string]$FilePath,
        [string[]]$ArgumentList,
        [string]$WorkingDirectory = ""
    )
    if ($WorkingDirectory) {
        Push-Location $WorkingDirectory
    }
    try {
        & $FilePath @ArgumentList
        if ($LASTEXITCODE -ne 0) {
            throw "Command failed with exit code ${LASTEXITCODE}: $FilePath $($ArgumentList -join ' ')"
        }
    } finally {
        if ($WorkingDirectory) {
            Pop-Location
        }
    }
}

function Resolve-AfBinary {
    param(
        [string]$ExplicitPath,
        [string]$RepoRoot,
        [string]$PrimaryRepoRoot,
        [string]$ArchTag
    )
    if (-not [string]::IsNullOrWhiteSpace($ExplicitPath)) {
        if (-not (Test-Path -LiteralPath $ExplicitPath -PathType Leaf)) {
            throw "Explicit -AfExe path does not exist: $ExplicitPath"
        }
        return (Resolve-Path -LiteralPath $ExplicitPath).Path
    }

    $candidates = @(
        (Join-Path $RepoRoot "vendor\af\win32-$ArchTag\af.exe")
    )
    if ($PrimaryRepoRoot) {
        $candidates += (Join-Path $PrimaryRepoRoot "vendor\af\win32-$ArchTag\af.exe")
    }

    foreach ($candidate in $candidates) {
        if (Test-Path -LiteralPath $candidate -PathType Leaf) {
            return (Resolve-Path -LiteralPath $candidate).Path
        }
    }

    $cmd = Get-Command af.exe -ErrorAction SilentlyContinue
    if ($cmd -and $cmd.Source -and (Test-Path -LiteralPath $cmd.Source -PathType Leaf)) {
        return $cmd.Source
    }
    return ""
}

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RootDir = (Resolve-Path (Join-Path $ScriptDir "..")).Path
$RepoRoot = (Resolve-Path (Join-Path $RootDir "..\..")).Path
$PrimaryRepoRoot = Resolve-PrimaryRepoRoot -RepoRoot $RepoRoot
$ArchTag = Resolve-ArchTag

$ManifestPath = Join-Path $RootDir "Cargo.toml"
$ServerManifestPath = Join-Path $RepoRoot "server-rs\Cargo.toml"
$BinSrc = Join-Path $RootDir "target\release\desk-gpui.exe"
$ServerBinSrc = Join-Path $RepoRoot "server-rs\target\dist\af-desk-server.exe"
$DistRoot = if ([string]::IsNullOrWhiteSpace($OutDir)) {
    Join-Path $RootDir "dist"
} else {
    $OutDir
}
$BundleName = "AgentFlow-Desk-GPUI-windows-$ArchTag"
$StageDir = Join-Path $DistRoot $BundleName
$StageBinDir = Join-Path $StageDir "bin"
$ZipPath = Join-Path $DistRoot "$BundleName.zip"

$AppDir = Join-Path $RepoRoot "app"
$DrizzleDir = Join-Path $RepoRoot "server-rs\crates\af-desk-db\migrations"
$WebDistDir = Join-Path $AppDir "apps\web\dist"

if (-not $SkipBuild) {
    Write-Host "Building release desk-gpui.exe..."
    Invoke-CheckedCommand -FilePath "cargo" -ArgumentList @("build", "--release", "--manifest-path", $ManifestPath)

    Write-Host "Building dist af-desk-server.exe..."
    Invoke-CheckedCommand -FilePath "cargo" -ArgumentList @("build", "--profile", "dist", "--manifest-path", $ServerManifestPath, "--offline", "--locked")

    if ((-not (Test-Path -LiteralPath $WebDistDir -PathType Container)) -and
        (Test-Path -LiteralPath (Join-Path $AppDir "node_modules")) -and
        (Get-Command pnpm -ErrorAction SilentlyContinue)) {
        Write-Host "Building Web UI..."
        Invoke-CheckedCommand -FilePath "pnpm" -ArgumentList @("--dir", (Join-Path $AppDir "apps\web"), "build")
    }
}

if (-not (Test-Path -LiteralPath $BinSrc -PathType Leaf)) {
    throw "Release binary not found at $BinSrc. Re-run without -SkipBuild."
}
if (-not (Test-Path -LiteralPath $ServerBinSrc -PathType Leaf)) {
    throw "Release server binary not found at $ServerBinSrc. Re-run without -SkipBuild."
}

if ((-not (Test-Path -LiteralPath $DrizzleDir -PathType Container)) -and $PrimaryRepoRoot) {
    $fallbackDrizzle = Join-Path $PrimaryRepoRoot "server-rs\crates\af-desk-db\migrations"
    if (Test-Path -LiteralPath $fallbackDrizzle -PathType Container) {
        $DrizzleDir = $fallbackDrizzle
    }
}
if ((-not (Test-Path -LiteralPath $WebDistDir -PathType Container)) -and $PrimaryRepoRoot) {
    $fallbackWeb = Join-Path $PrimaryRepoRoot "app\apps\web\dist"
    if (Test-Path -LiteralPath $fallbackWeb -PathType Container) {
        $WebDistDir = $fallbackWeb
    }
}

if (Test-Path -LiteralPath $StageDir) {
    Remove-Item -LiteralPath $StageDir -Recurse -Force
}
New-Item -ItemType Directory -Path $StageDir -Force | Out-Null
New-Item -ItemType Directory -Path $StageBinDir -Force | Out-Null

Copy-Item -LiteralPath $BinSrc -Destination (Join-Path $StageDir "desk-gpui.exe") -Force
Copy-Item -LiteralPath $ServerBinSrc -Destination (Join-Path $StageBinDir "af-desk-server.exe") -Force

$ResolvedAf = Resolve-AfBinary -ExplicitPath $AfExe -RepoRoot $RepoRoot -PrimaryRepoRoot $PrimaryRepoRoot -ArchTag $ArchTag
if ($ResolvedAf) {
    Copy-Item -LiteralPath $ResolvedAf -Destination (Join-Path $StageBinDir "af.exe") -Force
    Write-Host "Bundled af.exe from $ResolvedAf"
} else {
    Write-Warning "af.exe not found; skipping optional af.exe bundling."
}

if (Test-Path -LiteralPath $DrizzleDir -PathType Container) {
    $StagedDrizzle = Join-Path $StageDir "drizzle"
    New-Item -ItemType Directory -Path $StagedDrizzle -Force | Out-Null
    Copy-Item -Path (Join-Path $DrizzleDir "*") -Destination $StagedDrizzle -Recurse -Force
} else {
    Write-Warning "$DrizzleDir not found; skipping drizzle migrations."
}

if (Test-Path -LiteralPath $WebDistDir -PathType Container) {
    $StagedWebDist = Join-Path $StageDir "web"
    New-Item -ItemType Directory -Path $StagedWebDist -Force | Out-Null
    Copy-Item -Path (Join-Path $WebDistDir "*") -Destination $StagedWebDist -Recurse -Force
} else {
    Write-Warning "$WebDistDir not found; skipping web UI assets."
}

if (Test-Path -LiteralPath $ZipPath) {
    Remove-Item -LiteralPath $ZipPath -Force
}
Write-Host "Creating portable zip archive: $ZipPath"
Compress-Archive -Path $StageDir -DestinationPath $ZipPath -Force

if (-not $SkipInstaller) {
    $WixCmd = Get-Command wix -ErrorAction SilentlyContinue
    $IsccCmd = Get-Command iscc -ErrorAction SilentlyContinue

    if ($WixCmd) {
        $WxsPath = Join-Path $DistRoot "$BundleName.wxs"
        $MsiPath = Join-Path $DistRoot "$BundleName-$Version.msi"
        $WixArch = if ($ArchTag -eq "arm64") { "arm64" } else { "x64" }
        $WxsContent = @"
<Wix xmlns="http://wixtoolset.org/schemas/v4/wxs">
  <Package Name="AgentFlow Desk GPUI" Manufacturer="AgentFlow" Version="$Version.0" UpgradeCode="6F1E5A9B-5F2C-4D87-A4A2-7D8B6C9E4F21" Scope="perUser">
    <MajorUpgrade DowngradeErrorMessage="A newer version of AgentFlow Desk GPUI is already installed." />
    <MediaTemplate EmbedCab="yes" />
    <StandardDirectory Id="LocalAppDataFolder">
      <Directory Id="INSTALLFOLDER" Name="AgentFlow Desk GPUI" />
    </StandardDirectory>
    <Feature Id="MainFeature" Title="AgentFlow Desk GPUI" Level="1">
      <Files Directory="INSTALLFOLDER" Include="$StageDir\**" />
    </Feature>
  </Package>
</Wix>
"@
        Set-Content -LiteralPath $WxsPath -Value $WxsContent -Encoding UTF8
        Write-Host "Building MSI installer via WiX: $MsiPath"
        Invoke-CheckedCommand -FilePath $WixCmd.Source -ArgumentList @("build", "-arch", $WixArch, "-o", $MsiPath, $WxsPath)
    } elseif ($IsccCmd) {
        $IssPath = Join-Path $DistRoot "$BundleName.iss"
        $SetupBase = "$BundleName-$Version-setup"
        $IssContent = @"
[Setup]
AppName=AgentFlow Desk GPUI
AppVersion=$Version
DefaultDirName={localappdata}\AgentFlow Desk GPUI
DefaultGroupName=AgentFlow Desk GPUI
OutputDir=$DistRoot
OutputBaseFilename=$SetupBase
Compression=lzma2
SolidCompression=yes
PrivilegesRequired=lowest

[Files]
Source: "$StageDir\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\AgentFlow Desk GPUI"; Filename: "{app}\desk-gpui.exe"
Name: "{autodesktop}\AgentFlow Desk GPUI"; Filename: "{app}\desk-gpui.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional icons:"; Flags: unchecked
"@
        Set-Content -LiteralPath $IssPath -Value $IssContent -Encoding UTF8
        Write-Host "Building EXE installer via Inno Setup: $DistRoot\$SetupBase.exe"
        Invoke-CheckedCommand -FilePath $IsccCmd.Source -ArgumentList @($IssPath)
    } else {
        Write-Host "Neither WiX ('wix') nor Inno Setup ('iscc') found on PATH; skipping optional installer build."
    }
}

Write-Host "Staged portable Windows bundle: $StageDir"
Write-Host "Created portable Windows zip:   $ZipPath"
