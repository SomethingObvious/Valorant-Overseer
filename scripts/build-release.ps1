param(
    [Parameter(Mandatory = $true)][string]$Version,
    [Parameter(Mandatory = $true)][string]$Output,
    [switch]$AllowDirty
)

. (Join-Path $PSScriptRoot "common.ps1")
Add-Type -AssemblyName System.IO.Compression.FileSystem
# .NET resolves a relative path against the process's folder, which cd doesn't move.
$Output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)

$Shipped = @(
    "assets/", "backend/", "docs/",
    ".gitattributes", ".gitignore", "README.md", "LICENSE.md", "VERSION", "runtime.json", "install.bat", "start.bat",
    "scripts/common.ps1", "scripts/close.ps1", "scripts/install.ps1", "scripts/start.ps1", "scripts/uninstall.ps1", "scripts/diagnose.ps1",
    "scripts/import_smoke.py", "scripts/python_probe.py", "scripts/verify_installed.py"
)
$Required = @("backend\run.py", "backend\app.py", "backend\requirements.txt", "start.bat", "install.bat",
    "runtime.json", "scripts\common.ps1", "scripts\close.ps1", "scripts\start.ps1", "scripts\shipped.txt", "overseer.exe", "overseer-setup.exe")

# The window and the wizard are gitignored, so they come from crates\target\release.
$Binaries = @("overseer.exe", "overseer-setup.exe")
$MaxKeptReleases = 2

function Get-FingerprintHash([string]$Name) {
    $stem = ($Name -split '\.')[0]
    if ($stem -match '-([0-9a-f]{16})$') { return $Matches[1].ToLowerInvariant() }
    return $null
}

function Remove-OldCargoReleases([string]$TargetDir, [string]$ReleaseVersion, [DateTime]$SinceUtc, [int]$Keep) {
    $releaseDir = Join-Path $TargetDir "release"
    $fpDir = Join-Path $releaseDir ".fingerprint"
    if (-not (Test-Path -LiteralPath $fpDir)) { return }

    # Cargo reads every active .fingerprint entry during a build, so hashes touched
    # since $SinceUtc belong to this release.
    $touched = New-Object 'System.Collections.Generic.HashSet[string]'
    foreach ($dir in (Get-ChildItem -LiteralPath $fpDir -Directory -ErrorAction SilentlyContinue)) {
        $hash = Get-FingerprintHash $dir.Name
        if (-not $hash) { continue }
        $hit = Get-ChildItem -LiteralPath $dir.FullName -File -ErrorAction SilentlyContinue |
            Where-Object { $_.LastAccessTimeUtc -ge $SinceUtc -or $_.LastWriteTimeUtc -ge $SinceUtc } |
            Select-Object -First 1
        if ($hit) { [void]$touched.Add($hash) }
    }
    # If LastAccessTime updates are disabled on this drive, a cached build touches
    # nothing; skip pruning instead of removing active dependencies.
    if ($touched.Count -eq 0) { return }

    $stampDir = Join-Path $TargetDir ".release-builds"
    $null = New-Item -ItemType Directory -Force -Path $stampDir
    $stampFile = Join-Path $stampDir "$ReleaseVersion.txt"
    [System.IO.File]::WriteAllLines($stampFile, ($touched | Sort-Object))

    $manifests = @(Get-ChildItem -LiteralPath $stampDir -File -Filter "*.txt" |
            Sort-Object LastWriteTimeUtc -Descending)
    $kept = @($manifests | Where-Object { $_.FullName -eq $stampFile }) +
    @($manifests | Where-Object { $_.FullName -ne $stampFile } | Select-Object -First ([Math]::Max(0, $Keep - 1)))
    $keptPaths = @($kept | ForEach-Object { $_.FullName })
    foreach ($old in $manifests) {
        if ($keptPaths -notcontains $old.FullName) { Remove-Item -Force -LiteralPath $old.FullName }
    }

    $keepHashes = New-Object 'System.Collections.Generic.HashSet[string]'
    foreach ($file in $kept) {
        foreach ($line in [System.IO.File]::ReadAllLines($file.FullName)) {
            $trimmed = $line.Trim()
            if ($trimmed) { [void]$keepHashes.Add($trimmed) }
        }
    }

    foreach ($sub in "deps", "build", ".fingerprint", "") {
        $dir = if ($sub) { Join-Path $releaseDir $sub } else { $releaseDir }
        if (-not (Test-Path -LiteralPath $dir)) { continue }
        foreach ($item in (Get-ChildItem -LiteralPath $dir -Force -ErrorAction SilentlyContinue)) {
            $hash = Get-FingerprintHash $item.Name
            if ($hash -and (-not $keepHashes.Contains($hash))) {
                Remove-Item -Recurse -Force -LiteralPath $item.FullName -ErrorAction SilentlyContinue
            }
        }
    }

    # Cargo never prunes old incremental sessions on its own.
    $incDir = Join-Path $TargetDir "debug\incremental"
    if (Test-Path -LiteralPath $incDir) {
        foreach ($crateDir in (Get-ChildItem -LiteralPath $incDir -Directory -ErrorAction SilentlyContinue)) {
            $sessions = @(Get-ChildItem -LiteralPath $crateDir.FullName -Directory -Filter "s-*" -ErrorAction SilentlyContinue |
                    Sort-Object LastWriteTimeUtc -Descending)
            foreach ($oldSession in ($sessions | Select-Object -Skip $Keep)) {
                Remove-Item -Recurse -Force -LiteralPath $oldSession.FullName -ErrorAction SilentlyContinue
            }
        }
    }
}

function Remove-OldReleaseZips([string]$OutDir, [string]$CurrentZip, [int]$Keep) {
    $zips = @(Get-ChildItem -LiteralPath $OutDir -File -Filter "overseer-v*.zip" -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTimeUtc -Descending)
    $others = @($zips | Where-Object { $_.FullName -ne $CurrentZip })
    foreach ($old in ($others | Select-Object -Skip ([Math]::Max(0, $Keep - 1)))) {
        Remove-Item -Force -LiteralPath $old.FullName
    }
}

function Stop-Build([string]$Message) {
    Fail $Message
    exit 1
}

function Invoke-Checked([string]$Exe, [string[]]$Arguments, [string]$Failed) {
    Invoke-Quietly { & $Exe @Arguments | Out-Host }
    if ($LASTEXITCODE -ne 0) { Stop-Build $Failed }
}

function Get-RepoFiles {
    # git writes UTF-8, and PowerShell reads it in the console's old code page. The
    # console belongs to the terminal, so it gets that code page back.
    $codePage = [Console]::OutputEncoding
    try {
        [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false
        $found = @(& git -c core.quotepath=off -C $Root ls-files --cached --others --exclude-standard)
    }
    finally { [Console]::OutputEncoding = $codePage }
    if ($LASTEXITCODE -ne 0) { Stop-Build "git couldn't list the files in the repository." }
    return $found
}

if ((Get-AppVersion) -ne $Version) { Stop-Build "VERSION file is '$(Get-AppVersion)' but you asked to build '$Version'." }
$manifest = Read-Manifest
if ($manifest.version -ne $Version) { Stop-Build "runtime.json version is '$($manifest.version)' but you asked to build '$Version'." }

$commit = "$(& git -C $Root rev-parse HEAD)".Trim()
if ($LASTEXITCODE -ne 0 -or $commit.Length -ne 40) { Stop-Build "Couldn't resolve the git commit." }
$dirty = [bool](& git -C $Root status --porcelain --untracked-files=normal)
if ($LASTEXITCODE -ne 0) { Stop-Build "git couldn't say whether the working tree has uncommitted changes." }
if ($dirty -and -not $AllowDirty) {
    Stop-Build "The working tree has uncommitted changes. Commit or stash them before a release build, or pass -AllowDirty for a local test build."
}
if ($dirty) { Warn "The working tree has uncommitted changes, so don't publish this build." }

Step "Picking tracked files from the allowlist"
$tracked = @(Get-RepoFiles)
$payload = @(foreach ($entry in $Shipped) {
        $found = @($tracked | Where-Object { $_ -eq $entry -or ($entry.EndsWith("/") -and $_.StartsWith($entry)) })
        if ($found.Count -eq 0) { Stop-Build "The allowlist names $entry, and the repository has no such file." }
        $found
    })
foreach ($file in $payload) {
    $hit = $ReleaseForbidden | Where-Object { $file -match $_ } | Select-Object -First 1
    if ($hit) { Stop-Build "An allowlisted file matches a forbidden pattern: $file ($hit)" }
}
if ($payload.Count -lt 40) { Stop-Build "Only $($payload.Count) files were picked, which is too few. Check the allowlist." }
Ok "$($payload.Count) files selected."

Step "Building the window and the wizard"
$cargo = Get-Cargo
if (-not $cargo) { Stop-Build "cargo isn't installed. Run scripts\setup.ps1." }
# cargo can be set to build into another folder, and an old exe here would then
# ship. It puts an unchanged one back without compiling it.
foreach ($name in $Binaries) {
    $exe = Join-Path $Root "crates\target\release\$name"
    if (Test-Path -LiteralPath $exe) { Remove-Item -Force -LiteralPath $exe }
}
# From crates, or cargo wouldn't read the flags in crates\.cargo\config.toml.
$buildStart = [DateTime]::UtcNow.AddSeconds(-2)
Push-Location (Join-Path $Root "crates")
try { Invoke-Checked -Exe $cargo -Arguments @("build", "--release", "--locked") -Failed "cargo build failed. Nothing was built." }
finally { Pop-Location }
Remove-OldCargoReleases -TargetDir (Join-Path $Root "crates\target") -ReleaseVersion $Version -SinceUtc $buildStart -Keep $MaxKeptReleases
foreach ($name in $Binaries) {
    $exe = Join-Path $Root "crates\target\release\$name"
    if (-not (Test-Path -LiteralPath $exe)) { Stop-Build "cargo build didn't write crates\target\release\$name." }
    $fault = Get-BinaryFault $exe $Version
    if ($fault) { Stop-Build $fault }
    # Rust writes the source path of every panic location into the exe, and
    # the registry and toolchain sit under the user folder unless a
    # --remap-path-prefix rustflag rewrites them.
    $bytes = [System.IO.File]::ReadAllText($exe, [System.Text.Encoding]::GetEncoding(28591))
    if ($bytes.IndexOf($env:USERPROFILE, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
        Stop-Build "crates\target\release\$name has your user folder in it. Add --remap-path-prefix to the rustflags in crates\.cargo\config.toml and build again."
    }
}
Ok "Both are v$Version and carry no user folder."

$work = Join-Path $env:TEMP ("vg-build-" + [Guid]::NewGuid().ToString("N"))
$stage = Join-Path $work "overseer-v$Version"
$null = New-Item -ItemType Directory -Force -Path $stage
try {
    foreach ($file in $payload) {
        $from = Join-Path $Root $file
        if (-not (Test-Path -LiteralPath $from)) { Stop-Build "A tracked file is missing from the working tree: $file" }
        $to = Join-Path $stage $file
        $null = New-Item -ItemType Directory -Force -Path (Split-Path -Parent $to)
        Copy-Item -Force -LiteralPath $from -Destination $to
    }
    foreach ($name in $Binaries) {
        Copy-Item -Force -LiteralPath (Join-Path $Root "crates\target\release\$name") -Destination (Join-Path $stage $name)
    }

    Step "Stripping comments and docstrings from the staged code"
    Invoke-Checked -Exe $VenvPy -Arguments @((Join-Path $PSScriptRoot "strip_comments.py"), $stage) -Failed "Stripping the Python comments failed. Nothing was built."
    Invoke-Checked -Exe "powershell.exe" -Arguments @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
        (Join-Path $PSScriptRoot "strip_script_comments.ps1"), "-Root", $stage) -Failed "Stripping the script comments failed. Nothing was built."
    Invoke-Checked -Exe $VenvPy -Arguments @("-m", "compileall", "-q", $stage) -Failed "The staged Python doesn't byte-compile after stripping."
    Get-ChildItem -LiteralPath $stage -Recurse -Directory -Filter "__pycache__" | Remove-Item -Recurse -Force
    Ok "Stripped the Python, PowerShell and batch comments, and the staged Python still byte-compiles."

    # What the uninstaller may delete, since the folder can hold other files too.
    $lines = Get-ChildItem -LiteralPath $stage -Recurse -File | ForEach-Object {
        "$((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash) $($_.FullName.Substring($stage.Length + 1))"
    }
    Write-Text (Join-Path $stage "scripts\shipped.txt") ($lines -join "`r`n")

    Step "Scanning the staged tree for secrets, caches and developer paths"
    $staged = @(Get-ChildItem -LiteralPath $stage -Recurse -File)
    foreach ($file in $staged) {
        $rel = $file.FullName.Substring($stage.Length + 1) -replace '\\', '/'
        if ($ReleaseForbidden | Where-Object { "/$rel" -match $_ }) { Stop-Build "A forbidden file is in the staged tree: $rel" }
    }
    Invoke-Checked -Exe "powershell.exe" -Arguments @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
        (Join-Path $PSScriptRoot "scan-secrets.ps1"), "-Path", $stage) -Failed "The staged tree contains a secret. Nothing was built."
    Ok "No secrets, caches or personal paths found."

    Step "Checking encodings (.ps1 is UTF-8 with a BOM and CRLF, .bat is CRLF)"
    $badly = $staged | Where-Object { $_.Extension -in ".ps1", ".bat" } | ForEach-Object { Get-EncodingFault $_ } |
        Select-Object -First 1
    if ($badly) { Stop-Build $badly }
    Ok "Encodings OK."

    $null = New-Item -ItemType Directory -Force -Path $Output
    $zipPath = Join-Path $Output "overseer-v$Version.zip"
    $setupPath = Join-Path $Output "Valorant-Overseer-Setup.exe"
    foreach ($old in $zipPath, $setupPath) { if (Test-Path -LiteralPath $old) { Remove-Item -Force -LiteralPath $old } }
    Step "Zipping $(Split-Path -Leaf $zipPath)"
    [System.IO.Compression.ZipFile]::CreateFromDirectory($stage, $zipPath, "Optimal", $false)

    Step "Extracting the zip again and checking it"
    $check = Join-Path $work "verify"
    [System.IO.Compression.ZipFile]::ExtractToDirectory($zipPath, $check)
    if ((Get-Content (Join-Path $check "VERSION") -Raw).Trim() -ne $Version) { Stop-Build "The zip's VERSION isn't $Version." }
    $missing = $Required | Where-Object { -not (Test-Path (Join-Path $check $_)) } | Select-Object -First 1
    if ($missing) { Stop-Build "The zip is missing a required file: $missing" }
    $badly = Get-ShippedFault $check
    if ($badly) { Stop-Build $badly }

    # The whole app in one download. The setup comes first, then the zip, then
    # the zip's length and OVSETUP1. The setup looks for exactly this tail on
    # itself (payload.rs in overseer-setup) and unpacks what comes before it.
    Step "Putting the zip inside $(Split-Path -Leaf $setupPath)"
    $setup = [System.IO.File]::ReadAllBytes((Join-Path $Root "crates\target\release\overseer-setup.exe"))
    $zip = [System.IO.File]::ReadAllBytes($zipPath)
    $tail = [byte[]]([BitConverter]::GetBytes([uint64]$zip.Length) + [System.Text.Encoding]::ASCII.GetBytes("OVSETUP1"))
    $stream = [System.IO.File]::Create($setupPath)
    try { foreach ($part in $setup, $zip, $tail) { $stream.Write($part, 0, $part.Length) } }
    finally { $stream.Dispose() }
    if ((Get-Item -LiteralPath $setupPath).Length -ne $setup.Length + $zip.Length + $tail.Length) { Stop-Build "$setupPath came out the wrong size." }
    Remove-OldReleaseZips -OutDir $Output -CurrentZip $zipPath -Keep $MaxKeptReleases
    Ok "The setup carries the app."

    Write-Host ""
    Ok "Release artifact built and verified:"
    Note "  $setupPath"
    Note "  $zipPath"
    $state = ""
    if ($dirty) { $state = " (uncommitted changes)" }
    Note "  commit $commit$state"
    exit 0
}
finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
