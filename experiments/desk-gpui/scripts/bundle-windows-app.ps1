<#
.SYNOPSIS
    Builds and stages a self-contained Windows portable bundle (and optional MSI/EXE installer)
    for AgentFlow Desk GPUI.

.DESCRIPTION
    Mirrors experiments/desk-gpui/scripts/bundle-macos-app.sh for Windows x64/ARM64:
      1. Builds the release `desk-gpui.exe` binary via Cargo.
      2. Builds the standalone Desk server + web UI via `pnpm --dir app build` (when missing or not skipped).
      3. Stages a self-contained portable directory containing:
           - desk-gpui.exe
           - node.exe
           - af.exe (optional, copied when located)
           - desk-server\dist\cli.js, desk-server\dist\runner.js, etc.
           - desk-server\package.json
           - desk-server\node_modules\
           - desk-server\apps\web\dist\
      4. Packages the portable directory into a `.zip` archive.
      5. Optionally builds an `.msi` installer via WiX Toolset (`wix`) or an `.exe` installer
         via Inno Setup (`iscc`) when either tool is installed on PATH.

.PREREQUISITES
    - Windows 10/11 (PowerShell 5.1+ or PowerShell 7+)
    - Rust MSVC toolchain (`cargo`, Visual Studio Build Tools with C++ & Windows SDK)
    - Node.js 24+ (`node.exe`, `npm`) and `pnpm`
    - Optional: WiX Toolset v4+ (`wix`) for `.msi` output, or Inno Setup 6 (`iscc`) for `.exe` installer

.EXAMPLE
    pwsh -File experiments/desk-gpui/scripts/bundle-windows-app.ps1
    pwsh -File experiments/desk-gpui/scripts/bundle-windows-app.ps1 -SkipBuild -SkipInstaller
    pwsh -File experiments/desk-gpui/scripts/bundle-windows-app.ps1 -NodeExe "C:\Program Files\nodejs\node.exe" -AfExe "C:\tools\af.exe"
#>

[CmdletBinding()]
param(
    [switch]$SkipBuild,
    [switch]$SkipInstaller,
    [string]$NodeExe = "",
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

function Resolve-NodeBinary {
    param([string]$ExplicitPath)
    if (-not [string]::IsNullOrWhiteSpace($ExplicitPath)) {
        if (-not (Test-Path -LiteralPath $ExplicitPath -PathType Leaf)) {
            throw "Explicit -NodeExe path does not exist: $ExplicitPath"
        }
        return (Resolve-Path -LiteralPath $ExplicitPath).Path
    }
    if (-not [string]::IsNullOrWhiteSpace($env:AFDESK_NODE_BIN) -and (Test-Path -LiteralPath $env:AFDESK_NODE_BIN -PathType Leaf)) {
        return (Resolve-Path -LiteralPath $env:AFDESK_NODE_BIN).Path
    }
    $cmd = Get-Command node.exe -ErrorAction SilentlyContinue
    if (-not $cmd) {
        $cmd = Get-Command node -ErrorAction SilentlyContinue
    }
    if ($cmd -and $cmd.Source -and (Test-Path -LiteralPath $cmd.Source -PathType Leaf)) {
        return $cmd.Source
    }
    foreach ($fallback in @(
        "C:\Program Files\nodejs\node.exe",
        "C:\Program Files (x86)\nodejs\node.exe"
    )) {
        if (Test-Path -LiteralPath $fallback -PathType Leaf) {
            return $fallback
        }
    }
    throw "Unable to locate node.exe. Install Node.js 24+ or pass -NodeExe <path>."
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
        (Join-Path $RepoRoot "vendor\af\win32-$ArchTag\af.exe"),
        (Join-Path $RepoRoot "app\apps\desktop\release\win-unpacked\resources\bin\af.exe")
    )
    if ($PrimaryRepoRoot) {
        $candidates += @(
            (Join-Path $PrimaryRepoRoot "vendor\af\win32-$ArchTag\af.exe"),
            (Join-Path $PrimaryRepoRoot "app\apps\desktop\release\win-unpacked\resources\bin\af.exe")
        )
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
$BinSrc = Join-Path $RootDir "target\release\desk-gpui.exe"
$DistRoot = if ([string]::IsNullOrWhiteSpace($OutDir)) {
    Join-Path $RootDir "dist"
} else {
    $OutDir
}
$BundleName = "AgentFlow-Desk-GPUI-windows-$ArchTag"
$StageDir = Join-Path $DistRoot $BundleName
$DeskServerDir = Join-Path $StageDir "desk-server"
$ZipPath = Join-Path $DistRoot "$BundleName.zip"

$AppDir = Join-Path $RepoRoot "app"
$CliDir = Join-Path $AppDir "apps\cli"
$CliDistDir = Join-Path $CliDir "dist"
$WebDistDir = Join-Path $AppDir "apps\web\dist"

if (-not $SkipBuild) {
    Write-Host "Building release desk-gpui.exe..."
    Invoke-CheckedCommand -FilePath "cargo" -ArgumentList @("build", "--release", "--manifest-path", $ManifestPath)

    if ((Test-Path -LiteralPath (Join-Path $AppDir "node_modules")) -and (Get-Command pnpm -ErrorAction SilentlyContinue)) {
        Write-Host "Building AgentFlow Desk server and web UI via pnpm --dir app build..."
        Invoke-CheckedCommand -FilePath "pnpm" -ArgumentList @("--dir", $AppDir, "build")
    } elseif (-not (Test-Path -LiteralPath (Join-Path $CliDistDir "cli.js"))) {
        Write-Warning "pnpm or app\node_modules not found and $CliDistDir\cli.js is missing; run 'pnpm --dir app build' first."
    }
}

if (-not (Test-Path -LiteralPath $BinSrc -PathType Leaf)) {
    throw "Release binary not found at $BinSrc. Re-run without -SkipBuild."
}

if ((-not (Test-Path -LiteralPath (Join-Path $CliDistDir "cli.js"))) -and $PrimaryRepoRoot) {
    $fallbackCli = Join-Path $PrimaryRepoRoot "app\apps\cli"
    if (Test-Path -LiteralPath (Join-Path $fallbackCli "dist\cli.js")) {
        $CliDir = $fallbackCli
        $CliDistDir = Join-Path $fallbackCli "dist"
    }
    $fallbackWeb = Join-Path $PrimaryRepoRoot "app\apps\web\dist"
    if ((-not (Test-Path -LiteralPath $WebDistDir)) -and (Test-Path -LiteralPath $fallbackWeb)) {
        $WebDistDir = $fallbackWeb
    }
}

if (Test-Path -LiteralPath $StageDir) {
    Remove-Item -LiteralPath $StageDir -Recurse -Force
}
New-Item -ItemType Directory -Path $StageDir -Force | Out-Null
New-Item -ItemType Directory -Path (Join-Path $DeskServerDir "dist") -Force | Out-Null

Copy-Item -LiteralPath $BinSrc -Destination (Join-Path $StageDir "desk-gpui.exe") -Force

$ResolvedNode = Resolve-NodeBinary -ExplicitPath $NodeExe
Copy-Item -LiteralPath $ResolvedNode -Destination (Join-Path $StageDir "node.exe") -Force
Write-Host "Bundled node.exe from $ResolvedNode"

$ResolvedAf = Resolve-AfBinary -ExplicitPath $AfExe -RepoRoot $RepoRoot -PrimaryRepoRoot $PrimaryRepoRoot -ArchTag $ArchTag
if ($ResolvedAf) {
    Copy-Item -LiteralPath $ResolvedAf -Destination (Join-Path $StageDir "af.exe") -Force
    Write-Host "Bundled af.exe from $ResolvedAf"
} else {
    Write-Warning "af.exe not found; skipping optional af.exe bundling."
}

if (Test-Path -LiteralPath (Join-Path $CliDistDir "cli.js")) {
    Copy-Item -Path (Join-Path $CliDistDir "*") -Destination (Join-Path $DeskServerDir "dist") -Recurse -Force
    Get-ChildItem -Path (Join-Path $DeskServerDir "dist") -Filter "*.map" -Recurse -File | Remove-Item -Force

    if (Test-Path -LiteralPath $WebDistDir -PathType Container) {
        $StagedWebDist = Join-Path $DeskServerDir "apps\web\dist"
        New-Item -ItemType Directory -Path $StagedWebDist -Force | Out-Null
        Copy-Item -Path (Join-Path $WebDistDir "*") -Destination $StagedWebDist -Recurse -Force
    }

    $CliPkgPath = Join-Path $CliDir "package.json"
    $StagedPkgPath = Join-Path $DeskServerDir "package.json"
    if (Test-Path -LiteralPath $CliPkgPath -PathType Leaf) {
        $srcPkg = Get-Content -LiteralPath $CliPkgPath -Raw -Encoding UTF8 | ConvertFrom-Json
        $pkgVersion = if ($srcPkg.version) { [string]$srcPkg.version } else { $Version }
        $deps = if ($srcPkg.dependencies) { $srcPkg.dependencies } else { @{} }
        $runtimePkg = [ordered]@{
            name         = "agentflow-desk-server"
            private      = $true
            version      = $pkgVersion
            type         = "module"
            dependencies = $deps
        }
        $runtimePkg | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $StagedPkgPath -Encoding UTF8
    } else {
        @{
            name         = "agentflow-desk-server"
            private      = $true
            version      = $Version
            type         = "module"
            dependencies = @{
                "@napi-rs/keyring" = "^2.1.2"
                "node-pty"         = "1.1.0"
                "playwright-core"  = "1.64.1"
            }
        } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $StagedPkgPath -Encoding UTF8
    }

    $prebuiltCandidates = @(
        (Join-Path $RepoRoot "app\apps\desktop\release\win-unpacked\resources\app\node_modules")
    )
    if ($PrimaryRepoRoot) {
        $prebuiltCandidates += (Join-Path $PrimaryRepoRoot "app\apps\desktop\release\win-unpacked\resources\app\node_modules")
    }

    $prebuiltNm = ""
    foreach ($candidate in $prebuiltCandidates) {
        if ((Test-Path -LiteralPath (Join-Path $candidate "@napi-rs\keyring")) -and
            (Test-Path -LiteralPath (Join-Path $candidate "node-pty")) -and
            (Test-Path -LiteralPath (Join-Path $candidate "playwright-core"))) {
            $prebuiltNm = $candidate
            break
        }
    }

    if ($prebuiltNm) {
        Copy-Item -LiteralPath $prebuiltNm -Destination (Join-Path $DeskServerDir "node_modules") -Recurse -Force
        Write-Host "Bundled Desk server runtime dependencies from $prebuiltNm"
    } elseif (Get-Command npm -ErrorAction SilentlyContinue) {
        Write-Host "Installing Desk server runtime dependencies in $DeskServerDir..."
        Invoke-CheckedCommand -FilePath "npm" -ArgumentList @("install", "--omit=dev", "--no-audit", "--no-fund", "--no-package-lock") -WorkingDirectory $DeskServerDir
    } else {
        Write-Warning "npm not found; desk-server\node_modules was not installed."
    }

    foreach ($expected in @("cli.js", "runner.js")) {
        $checkPath = Join-Path $DeskServerDir "dist\$expected"
        if (-not (Test-Path -LiteralPath $checkPath -PathType Leaf)) {
            Write-Warning "Expected server artifact not present: $checkPath"
        }
    }
} else {
    Write-Warning "$CliDistDir\cli.js not found; desk-server was not staged."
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
