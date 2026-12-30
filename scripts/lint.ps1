param(
    [switch]$Fix,
    [switch]$Staged
)

# The one lint entry point, run by the hooks. Every check is fatal, and it stays PowerShell 5.1 compatible.
#
#   scripts\lint.ps1            everything, read-only
#   scripts\lint.ps1 -Fix       apply the safe automatic fixes first
#   scripts\lint.ps1 -Staged    only files staged for commit, and without the tests,
#                               clippy, cargo doc, and network steps, which pre-push runs

$ErrorActionPreference = "Stop"

. (Join-Path $PSScriptRoot "common.ps1")

$Script:AutoFix = [bool]$Fix
$Script:StagedOnly = [bool]$Staged

$Failed = @()

function Invoke-Step([string]$Name, [scriptblock]$Body) {
    Write-Host ""
    Write-Host "> $Name" -ForegroundColor White
    $ok = $false
    try { $ok = [bool](& $Body) } catch {
        Write-Host "  x $($_.Exception.Message)" -ForegroundColor Red
        $ok = $false
    }
    if (-not $ok) { $script:Failed += $Name }
}

function Test-Tool([string]$Name) {
    if (Get-Command $Name -ErrorAction SilentlyContinue) { return $true }
    Write-Host "  x $Name is not installed. Run scripts\setup.ps1." -ForegroundColor Red
    return $false
}

function Invoke-Native([string]$Exe, [string[]]$Arguments) {
    $prev = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try { & $Exe @Arguments 2>&1 | Out-Host; return ($LASTEXITCODE -eq 0) }
    finally { $ErrorActionPreference = $prev }
}

# Most steps read the disk, so a staged file has to be the same there.
function Get-EditedSinceStaged {
    $edited = @(& git -c core.quotepath=off -C $Root diff --name-only)
    if ($LASTEXITCODE -ne 0) { throw "git couldn't compare the staged files with the disk." }
    return $TrackedFiles | Where-Object { $edited -contains $_ }
}

function Get-FullPath([string]$Rel) { return (Join-Path $Root ($Rel -replace '/', '\')) }
if (-not (Test-Path -LiteralPath (Get-FullPath "scripts/lint.ps1"))) { throw "Get-FullPath can't find scripts/lint.ps1." }

# The index blob in staged mode, so an edit after git add can't slip past.
function Get-TrackedText([string]$Rel) {
    if ($Script:StagedOnly) {
        $prev = $ErrorActionPreference
        $ErrorActionPreference = "Continue"
        try { $text = (& git -C $Root show ":$Rel" 2>$null) -join "`n" } finally { $ErrorActionPreference = $prev }
        return $text
    }
    $full = Get-FullPath $Rel
    if (-not (Test-Path -LiteralPath $full)) { return "" }
    return [System.IO.File]::ReadAllText($full)
}

function Test-BinaryFile([string]$Rel) {
    $full = Get-FullPath $Rel
    if (-not (Test-Path -LiteralPath $full)) { return $true }
    $bytes = [System.IO.File]::ReadAllBytes($full)
    $probe = [Math]::Min($bytes.Length, 8192)
    for ($i = 0; $i -lt $probe; $i++) { if ($bytes[$i] -eq 0) { return $true } }
    return $false
}

$SuppressionAllowlist = '^(scripts/lint\.ps1|pyproject\.toml|scripts/PSScriptAnalyzerSettings\.psd1)$'
$SuppressionPattern =
'#\s*(noqa|nosec|type:\s*ignore|(ruff|flake8|mypy|pyright|isort):|(pylint|yapf):\s*disable|fmt:\s*(off|skip))' +
'|eslint-disable' +
'|markdownlint-(disable|restore|capture|configure)' +
'|SuppressMessage' +
'|PSScriptAnalyzer\s*-\s*disable' +
'|gitleaks:allow' +
'|(yamllint|shellcheck)\s+disable' +
'|rustfmt::skip' +
'|\bno_type_check\b'
# Clippy rejects allow in this repository's own Rust, but lets expect through.
$RustSuppressionPattern = '#!?\[\s*(cfg_attr\b.*)?\b(allow|expect)\b'

function Test-NoSuppressions {
    $hits = @()
    foreach ($rel in $TrackedFiles) {
        if ($rel -match $SuppressionAllowlist) { continue }
        if (Test-BinaryFile $rel) { continue }
        $pattern = $SuppressionPattern
        if ($rel -match '\.rs$' -and $rel -notmatch '^crates/vendor/') { $pattern += "|$RustSuppressionPattern" }
        $n = 0
        foreach ($line in ((Get-TrackedText $rel) -split "`r?`n")) {
            $n++
            if ($line -match $pattern) { $hits += "${rel}:${n}: $($line.Trim())" }
        }
    }
    if ($hits.Count -eq 0) { Write-Host "  + none" -ForegroundColor Green; return $true }
    Write-Host "  x inline lint suppressions are not permitted:" -ForegroundColor Red
    foreach ($h in $hits) { Write-Host "      $h" -ForegroundColor Red }
    Write-Host "    Argue the exception in pyproject.toml or scripts\PSScriptAnalyzerSettings.psd1 instead." -ForegroundColor Red
    return $false
}

# A lint config in a subdirectory is a suppression nobody sees, and untracked ones count.
$ConfigNames = @("ruff.toml", ".ruff.toml", "pyproject.toml", "setup.cfg", "tox.ini",
    ".flake8", ".markdownlint-cli2.jsonc", ".markdownlint-cli2.cjs", ".markdownlint-cli2.mjs",
    ".markdownlint.jsonc", ".markdownlint.json", ".markdownlint.yaml", ".markdownlint.yml",
    ".markdownlint.cjs", ".markdownlint.mjs", "package.json", ".editorconfig",
    "mypy.ini", ".mypy.ini", "typos.toml", ".typos.toml", "_typos.toml",
    ".yamllint", ".yamllint.yaml")
$ConfigHomes = @{
    "clippy.toml"                   = "crates"
    ".clippy.toml"                  = "crates"
    "rustfmt.toml"                  = "crates"
    ".rustfmt.toml"                 = "crates"
    "deny.toml"                     = "crates"
    ".deny.toml"                    = "crates"
    "PSScriptAnalyzerSettings.psd1" = "scripts"
    ".markdownlint-cli2.yaml"       = "scripts"
    ".yamllint.yml"                 = "scripts"
    ".gitleaks.toml"                = "scripts"
    # These only switch checks off, so no folder is their home.
    ".gitleaksignore"               = $null
    ".shellcheckrc"                 = $null
    "shellcheckrc"                  = $null
    ".ignore"                       = $null
    "kittest.toml"                  = $null
}

function Test-NoNestedConfig {
    $hits = @()
    # A linked worktree inside this folder has configs of its own. Only git's own
    # list counts, since a stray .git file would hide a folder otherwise.
    $trees = @(& git -C $Root worktree list --porcelain | Where-Object { $_ -like "worktree $($Root -replace '\\', '/')/*" } |
            ForEach-Object { ($_.Substring(9) -replace '/', '\') + '\' })
    foreach ($file in (Get-ChildItem -LiteralPath $Root -Recurse -File -Force)) {
        if ($trees | Where-Object { $file.FullName.StartsWith($_, [StringComparison]::OrdinalIgnoreCase) }) { continue }
        $dir = $file.DirectoryName.Substring($Root.TrimEnd('\').Length).Trim('\')
        if ("\$dir\" -match '\\(\.git|\.venv|node_modules|__pycache__|dist|target)\\') { continue }
        if ($ConfigHomes.ContainsKey($file.Name)) {
            if ($dir -eq $ConfigHomes[$file.Name]) { continue }
        }
        elseif ($ConfigNames -notcontains $file.Name) { continue }
        # A ruff.toml or mypy.ini beside pyproject.toml would win over it.
        elseif ($dir -eq "" -and $file.Name -in "pyproject.toml", ".editorconfig") { continue }
        $hits += $file.FullName.Substring($Root.Length).TrimStart('\')
    }
    if ($hits.Count -eq 0) { Write-Host "  + configuration is only where it belongs" -ForegroundColor Green; return $true }
    Write-Host "  x lint configuration has one home each, and these are elsewhere:" -ForegroundColor Red
    foreach ($h in $hits) { Write-Host "      $h" -ForegroundColor Red }
    return $false
}

function Test-NoMail {
    $hits = @()
    foreach ($rel in $TrackedFiles) {
        if ($rel -match '^\.github/(workflows/|dependabot\.ya?ml$|FUNDING\.ya?ml$)' -or
            $rel -match '(^|/)CODEOWNERS$') {
            $hits += "$rel (a scheduled or automated job reports by mail)"
        }
    }
    foreach ($rel in $TrackedFiles) {
        if ($rel -match '^scripts/lint\.ps1$') { continue }
        if (Test-BinaryFile $rel) { continue }
        $n = 0
        foreach ($line in ((Get-TrackedText $rel) -split "`r?`n")) {
            $n++
            if ($line -match 'mailto:' -or (Find-Address $line)) { $hits += "${rel}:${n}: $($line.Trim())" }
        }
    }
    if ($hits.Count -eq 0) { Write-Host "  + nothing that emails anybody" -ForegroundColor Green; return $true }
    Write-Host "  x nothing here may email the maintainer:" -ForegroundColor Red
    foreach ($h in $hits) { Write-Host "      $h" -ForegroundColor Red }
    return $false
}

function Test-NoForeignNames {
    # A linked worktree has its own git folder, and the list is in the one it shares.
    $ForeignNameFile = Join-Path (& git -C $Root rev-parse --path-format=absolute --git-common-dir).Trim() "info\foreign-names.txt"
    if (-not (Test-Path -LiteralPath $ForeignNameFile)) {
        Write-Host "  x the list of names to keep out is missing. Put it at $ForeignNameFile, one pattern a line." -ForegroundColor Red
        return $false
    }
    $names = @(Get-Content -LiteralPath $ForeignNameFile -Encoding UTF8 |
            ForEach-Object { $_.Trim() } | Where-Object { $_ -and -not $_.StartsWith("#") })
    if ($names.Count -eq 0) {
        Write-Host "  x the list of names to keep out at $ForeignNameFile is empty." -ForegroundColor Red
        return $false
    }
    $hits = @()
    foreach ($rel in $TrackedFiles) {
        foreach ($name in $names) {
            if ($rel -match $name) { $hits += "${rel}: its path" }
        }
        if (Test-BinaryFile $rel) { continue }
        $n = 0
        foreach ($line in ((Get-TrackedText $rel) -split "`r?`n")) {
            $n++
            foreach ($name in $names) {
                if ($line -match $name) { $hits += "${rel}:${n}: $($line.Trim())" }
            }
        }
    }

    $prev = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try { $remotes = @(& git -C $Root remote -v 2>$null) } finally { $ErrorActionPreference = $prev }
    if ($LASTEXITCODE -ne 0) { throw "git couldn't list the remotes." }
    foreach ($r in $remotes) {
        foreach ($name in $names) {
            if ($r -match $name) { $hits += "git remote: $r" }
        }
    }

    if ($hits.Count -eq 0) {
        Write-Host "  + none of the names kept out" -ForegroundColor Green
        return $true
    }
    Write-Host "  x names kept out of this tree turned up:" -ForegroundColor Red
    foreach ($h in $hits) { Write-Host "      $h" -ForegroundColor Red }
    Write-Host "    Take the name out rather than the check." -ForegroundColor Red
    return $false
}

# Every host this program may talk to. There is deliberately no update server or telemetry.
$AllowedHosts = @(
    'pd\.', 'glz-?', 'shared\.', '.*\.a\.pvp\.net', '.*\.riotgames\.com',
    'riot-geo\.pas\.si\.riotgames\.com', 'clientconfig\.rpg\.riotgames\.com',
    'valorant-api\.com', 'media\.valorant-api\.com',
    # Pinned by SHA-256 and Authenticode in runtime.json.
    'www\.python\.org',
    # Its certificate's name, dates, and key are checked in offline_cert.
    'mln\.cx',
    'localhost', '127\.0\.0\.1'
)

# yt-dlp fetches a lineup's clip from these.
$ClipHosts = @('((www|m|music)\.)?youtube\.com', '(www\.)?youtu\.be', '((www|m|go|clips|player)\.)?twitch\.tv',
    '(www\.)?medal\.tv', '(www\.)?streamable\.com', '((www|mobile)\.)?x\.com', '((www|m|mobile)\.)?twitter\.com',
    '((www|m|vm|vt)\.)?tiktok\.com')

# Hosts that one file may name and the rest may not.
$FileHosts = @{
    # The release check, and the link to the release page that opens in the browser.
    "backend/newest.py"                      = @('github\.com')
    "crates/overseer-app/src/update.rs"      = @('github\.com')
    "backend/lineups.py"                     = $ClipHosts
    # The clip in the sample lineups, which nothing fetches. example.com is nobody's.
    "crates/overseer-app/src/lineups/mod.rs" = @('www\.youtube\.com', 'example\.com')
    "crates/overseer-app/src/shot.rs"        = @('example\.com')
    "crates/overseer-core/src/lineups.rs"    = @('example\.com')
}

# A value in the middle of a Python, PowerShell, or Rust string.
$Interpolation = '\{[^{}]*\}|\$\{[^}]*\}|\$\([^()]*\)|\$\w[\w:]*'

# The hosts kept in a constant that an address names, as in f"https://{HOST}/x".
function Get-ConstantHosts([string]$Value, [string]$Code) {
    foreach ($word in [regex]::Matches($Value, '[A-Za-z_]\w*')) {
        foreach ($m in [regex]::Matches($Code, "(?i)\b$($word.Value)\s*(?::[^=\r\n]+)?=\s*[a-z]?[`"']([\w-]+(?:\.[\w-]+)+)")) {
            $m.Groups[1].Value
        }
    }
}

$CodeFiles = '\.(py|ps1|bat|cmd)$|^crates/(?!vendor/).*\.rs$'

function Test-NoNewHosts {
    $hits = @()
    $code = @($TrackedFiles | Where-Object { $_ -match $CodeFiles } | ForEach-Object { Get-TrackedText $_ }) -join "`n"
    foreach ($rel in $TrackedFiles) {
        if ($rel -notmatch "$CodeFiles|\.json`$") { continue }
        if ($rel -match '^scripts/lint\.ps1$') { continue }
        $allowed = $AllowedHosts + @($FileHosts[$rel] | Where-Object { $_ })
        if ($rel -eq "backend/lineups.py") {
            $sites = [regex]::Match((Get-TrackedText $rel), '(?s)\b_CLIP_HOSTS\s*=(.*?)\)')
            if (-not $sites.Success) { $hits += "${rel}: _CLIP_HOSTS can't be found, so the clip sites can't be checked" }
            foreach ($m in [regex]::Matches($sites.Groups[1].Value, "[`"']([^`"']+)[`"']")) {
                $site = $m.Groups[1].Value
                if (-not ($ClipHosts | Where-Object { $site -match "^$_`$" })) { $hits += "${rel}: $site in _CLIP_HOSTS" }
            }
        }
        $n = 0
        foreach ($line in ((Get-TrackedText $rel) -split "`r?`n")) {
            $n++
            # Each value counts as an x, and only a host made of nothing else is let through.
            foreach ($m in [regex]::Matches($line, "(?i)(?:http|ws)s?://((?:$Interpolation|[^/\\?#\s`"')])+)")) {
                # A name and password can come before the host, and a port after it.
                $found = ((($m.Groups[1].Value -replace $Interpolation, "`0") -split '@')[-1] -split ':')[0]
                if ($found -match '^\.*\0[\0.]*$') { $named = @(Get-ConstantHosts $m.Groups[1].Value $code) }
                # One at the end is the path, as in f"https://host{path}".
                else { $named = @($found.TrimEnd("`0").Replace("`0", 'x')) }
                foreach ($name in $named) {
                    if (-not ($allowed | Where-Object { $name -match "^$_`$" })) { $hits += "${rel}:${n}: $name" }
                }
            }
        }
    }
    if ($hits.Count -eq 0) {
        Write-Host "  + no host outside the allowlist" -ForegroundColor Green
        return $true
    }
    Write-Host "  x this build talks to hosts that are not on the allowlist:" -ForegroundColor Red
    foreach ($h in $hits) { Write-Host "      $h" -ForegroundColor Red }
    Write-Host "    Add it to `$AllowedHosts with its reason, or take it out." -ForegroundColor Red
    return $false
}

# Nothing may replace the code on this machine except the person at the keyboard.
$SelfUpdatePattern = 'Test-UpdateAvailable|Get-LatestRelease|api\.github\.com|' +
'releases/latest|Expand-Archive|ExtractToDirectory|browser_download_url|' +
'autoupdate|auto-update'
$ReleaseCheck = 'backend/newest.py'
$ReleaseCheckCannot = 'requests\.(get|post|put|patch|request)\(|Session\(|stream=|' +
'allow_redirects=True|\.content\b|\.text\b|\.json\(|iter_content|\.raw\b|' +
'open\(|write_|subprocess|os\.system|os\.startfile|urlretrieve|urlopen'

function Test-NoSelfUpdate {
    $hits = @()
    foreach ($rel in $TrackedFiles) {
        if ($rel -notmatch $CodeFiles) { continue }
        if ($rel -match '^scripts/(lint|build-release|verify-release)\.ps1$') { continue }
        $asking = $rel -eq $ReleaseCheck
        $n = 0
        foreach ($line in ((Get-TrackedText $rel) -split "`r?`n")) {
            $n++
            # The window's link to the newest release, which opens in the browser.
            if ($rel -eq 'crates/overseer-app/src/update.rs') { $line = $line -replace 'releases/latest' }
            if ($asking) {
                if ($line -cmatch $ReleaseCheckCannot) {
                    $hits += "${rel}:${n}: the release check may only ask: $($line.Trim())"
                }
            }
            elseif ($line -match $SelfUpdatePattern) { $hits += "${rel}:${n}: $($line.Trim())" }
        }
    }
    if ($hits.Count -eq 0) {
        Write-Host "  + nothing here can update itself" -ForegroundColor Green
        return $true
    }
    Write-Host "  x this build must never update itself:" -ForegroundColor Red
    foreach ($h in $hits) { Write-Host "      $h" -ForegroundColor Red }
    return $false
}

# VALORANT only runs on Windows, so a platform branch is code nobody can reach.
$PlatformPattern = 'os\.name|sys\.platform|\$IsLinux|\$IsMacOS|\$IsWindows' +
'|["'']darwin["'']|["'']posix["'']|x-terminal-emulator' +
'|\btarget_(os|family|env)\b|\bcfg!?\(\s*(not\(\s*)?(windows|unix)\b|CARGO_CFG_TARGET_|getattr\(\s*subprocess\b'

function Test-WindowsOnly {
    $hits = @()
    foreach ($rel in $TrackedFiles) {
        if ($rel -match '^scripts/lint\.ps1$') { continue }
        if ($rel -notmatch $CodeFiles) { continue }
        $n = 0
        foreach ($line in ((Get-TrackedText $rel) -split "`r?`n")) {
            $n++
            if ($line -match $PlatformPattern) { $hits += "${rel}:${n}: $($line.Trim())" }
        }
    }
    if ($hits.Count -eq 0) { Write-Host "  + no unreachable platform branches" -ForegroundColor Green; return $true }
    Write-Host "  x Windows is the only target, so these branches can never run:" -ForegroundColor Red
    foreach ($h in $hits) { Write-Host "      $h" -ForegroundColor Red }
    return $false
}

# PowerShell is UTF-8 with a BOM and CRLF, .bat is CRLF, only PowerShell has a BOM, and nothing is UTF-16.
function Test-Encodings {
    $hits = @()
    foreach ($rel in $TrackedFiles) {
        $full = Get-FullPath $rel
        if (-not (Test-Path -LiteralPath $full)) { continue }
        $bytes = [System.IO.File]::ReadAllBytes($full)
        # Its zero bytes make it look binary, so every text check would skip it.
        if ($bytes.Length -ge 2 -and "$($bytes[0]),$($bytes[1])" -in "255,254", "254,255") {
            $hits += "$rel is UTF-16"
            continue
        }
        if (Test-BinaryFile $rel) { continue }
        $hasBom = ($bytes.Length -ge 3 -and $bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF)
        $text = [System.IO.File]::ReadAllText($full)
        $lfOnly = (($text -replace "`r`n", "") -match "`n")
        if ($rel -match '\.ps(1|d1|m1)$') {
            if (-not $hasBom) { $hits += "$rel is not UTF-8 with a BOM" }
            if ($lfOnly) { $hits += "$rel has LF-only line endings" }
        }
        elseif ($rel -match '\.(bat|cmd)$') {
            if ($hasBom) { $hits += "$rel has a byte-order mark" }
            if ($lfOnly) { $hits += "$rel has LF-only line endings" }
        }
        elseif ($hasBom) {
            $hits += "$rel has a byte-order mark"
        }
    }
    if ($hits.Count -eq 0) { Write-Host "  + encodings are right" -ForegroundColor Green; return $true }
    foreach ($h in $hits) { Write-Host "  x $h" -ForegroundColor Red }
    return $false
}

# check --fix before format, which is ruff's own order.
function Invoke-Ruff {
    if (-not (Test-Tool "ruff")) { return $false }
    $target = @($TrackedFiles | Where-Object { $_ -match '\.py$' } | ForEach-Object { Get-FullPath $_ })
    if ($target.Count -eq 0) { Write-Host "  + no Python files in scope" -ForegroundColor Green; return $true }
    $ok = $true
    if ($Script:AutoFix) {
        $ok = (Invoke-Native "ruff" (@("check", "--fix") + $target)) -and $ok
        $ok = (Invoke-Native "ruff" (@("format") + $target)) -and $ok
    }
    $ok = (Invoke-Native "ruff" (@("check") + $target)) -and $ok
    return (Invoke-Native "ruff" (@("format", "--check") + $target)) -and $ok
}

function Invoke-ScriptAnalyzerCheck {
    if (-not (Get-Module -ListAvailable PSScriptAnalyzer)) {
        Write-Host "  x PSScriptAnalyzer is not installed. Run scripts\setup.ps1." -ForegroundColor Red
        return $false
    }
    Import-Module PSScriptAnalyzer -ErrorAction Stop
    $target = @($TrackedFiles | Where-Object { $_ -match '\.(ps1|psd1|psm1)$' } |
            ForEach-Object { Get-FullPath $_ } |
            Where-Object { Test-Path -LiteralPath $_ })
    if ($target.Count -eq 0) { Write-Host "  + no PowerShell files in scope" -ForegroundColor Green; return $true }
    $settings = Join-Path $PSScriptRoot "PSScriptAnalyzerSettings.psd1"
    $found = @()
    foreach ($file in $target) { $found += @(Invoke-ScriptAnalyzer -Path $file -Settings $settings) }
    if ($found.Count -eq 0) { Write-Host "  + clean" -ForegroundColor Green; return $true }
    foreach ($f in $found) {
        $name = $f.ScriptName
        Write-Host "  x ${name}:$($f.Line) $($f.RuleName) $($f.Message)" -ForegroundColor Red
    }
    return $false
}

function Invoke-Markdownlint {
    if (-not (Test-Tool "markdownlint-cli2")) { return $false }
    Push-Location $Root
    try { return (Invoke-Native "markdownlint-cli2" @("--config", "scripts\.markdownlint-cli2.yaml")) } finally { Pop-Location }
}

function Invoke-Mypy {
    if (-not (Test-Tool "mypy")) { return $false }
    Push-Location $Root
    try { return (Invoke-Native "mypy" @()) } finally { Pop-Location }
}

function Invoke-Vulture {
    if (-not (Test-Tool "vulture")) { return $false }
    Push-Location $Root
    try {
        return (Invoke-Native "vulture" @("backend", "scripts",
                "--min-confidence", "80"))
    }
    finally { Pop-Location }
}

# The hook shims are the only shell in the tree.
function Invoke-Shellcheck {
    if (-not (Test-Tool "shellcheck")) { return $false }
    $target = @($TrackedFiles | Where-Object { $_ -match '^\.githooks/[a-z-]+$' } |
            ForEach-Object { Get-FullPath $_ } |
            Where-Object { (Test-Path -LiteralPath $_) -and (Test-Path -LiteralPath "$_.ps1") })
    if ($target.Count -eq 0) { Write-Host "  + no shell in scope" -ForegroundColor Green; return $true }
    return (Invoke-Native "shellcheck" (@("--severity=style", "--enable=all", "--shell=sh") + $target))
}

function Invoke-Yamllint {
    if (-not (Test-Tool "yamllint")) { return $false }
    $target = @($TrackedFiles | Where-Object { $_ -match '\.ya?ml$' } |
            ForEach-Object { Get-FullPath $_ })
    if ($target.Count -eq 0) { Write-Host "  + no YAML in scope" -ForegroundColor Green; return $true }
    return (Invoke-Native "yamllint" (@("-s", "-c", (Join-Path $PSScriptRoot ".yamllint.yml")) + $target))
}

function Invoke-Typos {
    if (-not (Test-Tool "typos")) { return $false }
    Push-Location $Root
    try { return (Invoke-Native "typos" @()) } finally { Pop-Location }
}

# dir finds a secret on disk, git finds one committed and then deleted.
function Invoke-Gitleaks {
    if (-not (Test-Tool "gitleaks")) { return $false }
    $options = @("--no-banner", "--redact", "--exit-code", "1", "--ignore-gitleaks-allow",
        "-c", (Join-Path $PSScriptRoot ".gitleaks.toml"), ".")
    # From the root, or a clone under a folder named target or dist would be skipped as build output.
    Push-Location $Root
    try {
        $ok = Invoke-Native "gitleaks" (@("dir") + $options)
        return (Invoke-Native "gitleaks" (@("git") + $options)) -and $ok
    }
    finally { Pop-Location }
}

function Invoke-PipAudit {
    if (-not (Test-Tool "pip-audit")) { return $false }
    return (Invoke-Native "pip-audit" @("-r", (Join-Path $Root "backend\requirements.txt"),
            "--progress-spinner", "off"))
}

function Test-PowerShellFormat {
    if (-not (Get-Module -ListAvailable PSScriptAnalyzer)) {
        Write-Host "  x PSScriptAnalyzer is not installed. Run scripts\setup.ps1." -ForegroundColor Red
        return $false
    }
    Import-Module PSScriptAnalyzer -ErrorAction Stop
    $bom = New-Object System.Text.UTF8Encoding($true)
    $bad = @()
    foreach ($rel in $TrackedFiles) {
        if ($rel -notmatch '\.ps1$') { continue }
        $full = Get-FullPath $rel
        if (-not (Test-Path -LiteralPath $full)) { continue }
        $text = [System.IO.File]::ReadAllText($full)
        $formatted = Invoke-Formatter -ScriptDefinition $text
        $formatted = ($formatted -replace "`r`n", "`n") -replace "`n", "`r`n"
        if ($formatted -ceq $text) { continue }
        if ($Script:AutoFix) {
            [System.IO.File]::WriteAllText($full, $formatted, $bom)
            continue
        }
        $bad += $rel
    }
    if ($bad.Count -eq 0) { Write-Host "  + formatted" -ForegroundColor Green; return $true }
    Write-Host "  x not formatted (run scripts\lint.ps1 -Fix):" -ForegroundColor Red
    foreach ($b in $bad) { Write-Host "      $b" -ForegroundColor Red }
    return $false
}

$SelfChecks = @("backend\encounter_log.py", "backend\history.py",
    "backend\live_match.py", "backend\lookups.py", "backend\read_depth.py",
    "backend\match_tally.py", "backend\kept_matches.py", "backend\your_client.py",
    "backend\match_lists.py", "backend\match_details.py", "backend\acts.py", "backend\ranks.py",
    "backend\identity.py", "backend\parties.py", "backend\player_stats.py",
    "backend\match_rows.py", "backend\row_fill.py", "backend\board.py", "backend\lobby.py",
    "backend\career_reader.py",
    "backend\rounds.py", "backend\smurf.py", "backend\career.py",
    "backend\offline_cert.py", "backend\offline_config.py", "backend\offline_helper.py",
    "backend\offline_launch.py", "backend\offline_line.py", "backend\offline_log.py",
    "backend\offline_programs.py", "backend\offline_proxy.py", "backend\offline_relay.py",
    "backend\offline_restart.py", "backend\offline_stand_in.py", "backend\offline_stream.py",
    "backend\offline_web.py", "backend\party_detector.py", "backend\past_games.py",
    "backend\overseerlog.py", "backend\tags.py", "backend\cards.py",
    "backend\atlas.py", "backend\clip_tools.py", "backend\clips.py", "backend\drawings.py",
    "backend\lineup_store.py", "backend\lineup_codes.py", "backend\lineup_archive.py",
    "backend\session_tracker.py", "backend\storefront.py", "backend\newest.py", "backend\agents.py", "backend\art.py",
    "backend\riot_client.py", "backend\riot_budget.py", "backend\riot_chat.py",
    "backend\riot_local.py", "backend\riot_log.py", "backend\riot_web.py",
    "backend\board_pulse.py", "backend\brief.py", "backend\kill_log.py",
    "backend\clean_match.py", "backend\peers.py", "backend\wording.py", "backend\match_reads.py",
    "backend\shield_pick.py", "backend\round_economy.py", "backend\likely_buy.py",
    "backend\player_lines.py", "backend\tendency_panel.py",
    "backend\match_cache.py", "backend\valapi.py",
    "backend\presence.py", "backend\ws_server.py")

$SelfCheckArgs = @{
    "backend\app.py"     = @("--self-check")
    "backend\run.py"     = @("--self-check")
    "backend\lineups.py" = @("--self-check")
}

function Invoke-SelfChecks {
    $py = $VenvPy
    if (-not (Test-Path $py)) {
        $cmd = Get-Command python -ErrorAction SilentlyContinue
        if (-not $cmd) {
            Write-Host "  x no .venv and no python on PATH. Run install.bat." -ForegroundColor Red
            return $false
        }
        $py = $cmd.Source
    }
    $ok = $true
    # Self-checks must pass the same whether VALORANT is running or not.
    $prevSource = $env:DATA_SOURCE
    $env:DATA_SOURCE = "demo"
    try {
        foreach ($rel in ($SelfChecks + @($SelfCheckArgs.Keys))) {
            $full = Join-Path $Root $rel
            if (-not (Test-Path $full)) {
                Write-Host "  x missing: $rel" -ForegroundColor Red
                $ok = $false
                continue
            }
            $extra = @()
            if ($SelfCheckArgs.ContainsKey($rel)) { $extra = $SelfCheckArgs[$rel] }
            if (-not (Invoke-Native $py (@($full) + $extra))) {
                Write-Host "  x self-check failed: $rel" -ForegroundColor Red
                $ok = $false
            }
        }
    }
    finally { $env:DATA_SOURCE = $prevSource }
    return $ok
}

function Test-StripRoundTrip {
    $py = $VenvPy
    if (-not (Test-Path $py)) {
        $cmd = Get-Command python -ErrorAction SilentlyContinue
        if (-not $cmd) { Write-Host "  x no python available" -ForegroundColor Red; return $false }
        $py = $cmd.Source
    }
    $work = Join-Path $env:TEMP ("vg-strip-" + [Guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Path $work -Force | Out-Null
    try {
        foreach ($rel in $TrackedFiles) {
            if ($rel -notmatch '\.(py|ps1|bat|cmd)$') { continue }
            $src = Get-FullPath $rel
            if (-not (Test-Path -LiteralPath $src)) { continue }
            $dst = Join-Path $work ($rel -replace '/', '\')
            New-Item -ItemType Directory -Force -Path (Split-Path -Parent $dst) | Out-Null
            Copy-Item -Force -LiteralPath $src -Destination $dst
        }
        if (-not (Invoke-Native $py @((Join-Path $PSScriptRoot "strip_comments.py"), $work))) { return $false }
        if (-not (Invoke-Native "powershell.exe" @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                    (Join-Path $PSScriptRoot "strip_script_comments.ps1"), "-Root", $work))) { return $false }
        if (-not (Invoke-Native $py @("-m", "compileall", "-q", $work))) {
            Write-Host "  x stripped Python does not byte-compile" -ForegroundColor Red
            return $false
        }
        Write-Host "  + strips clean and still compiles" -ForegroundColor Green
        return $true
    }
    finally { Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue }
}

function Test-Secrets {
    return (Invoke-Native "powershell.exe" @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
            (Join-Path $PSScriptRoot "scan-secrets.ps1"), "-Path", $Root))
}

function Invoke-Verifier([string]$Script) {
    return (Invoke-Native "powershell.exe" @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
            (Join-Path $PSScriptRoot $Script)))
}

function Invoke-Cargo([string[]]$Arguments) {
    $cargo = Get-Cargo
    if (-not $cargo) {
        Write-Host "  x cargo isn't installed. Install rustup." -ForegroundColor Red
        return $false
    }
    Push-Location (Join-Path $Root "crates")
    try { return (Invoke-Native $cargo $Arguments) } finally { Pop-Location }
}

function Invoke-CargoFormat {
    return (Invoke-Cargo @("fmt", "--all", "--", "--check"))
}

function Invoke-Clippy {
    return (Invoke-Cargo @("clippy", "--workspace", "--all-targets", "--locked", "--", "-D", "warnings"))
}

# With UPDATE_SNAPSHOTS set, a picture that differs is overwritten and its test passes.
function Invoke-CargoTest {
    $was = $env:UPDATE_SNAPSHOTS
    $env:UPDATE_SNAPSHOTS = $null
    try { return (Invoke-Cargo @("test", "--workspace", "--locked")) }
    finally { $env:UPDATE_SNAPSHOTS = $was }
}

# Rustdoc lints only fire under rustdoc.
function Invoke-CargoDoc {
    $was = $env:RUSTDOCFLAGS
    $env:RUSTDOCFLAGS = "-D warnings"
    try { return (Invoke-Cargo @("doc", "--workspace", "--no-deps", "--quiet", "--locked")) }
    finally { $env:RUSTDOCFLAGS = $was }
}

function Invoke-CargoDeny {
    $deny = Join-Path $env:USERPROFILE ".cargo\bin\cargo-deny.exe"
    if (-not ((Get-Command cargo-deny -ErrorAction SilentlyContinue) -or (Test-Path $deny))) {
        Write-Host "  x cargo-deny isn't installed. Run cargo install cargo-deny." -ForegroundColor Red
        return $false
    }
    return (Invoke-Cargo @("deny", "check"))
}

# git writes UTF-8, and PowerShell reads it in the console's old code page. The
# console belongs to the terminal, so it gets that code page back.
$codePage = [Console]::OutputEncoding
try {
    [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false

    if ($Script:StagedOnly) {
        $TrackedFiles = @(& git -c core.quotepath=off -C $Root diff --cached --name-only --diff-filter=ACMRT)
    }
    else {
        $TrackedFiles = @(& git -c core.quotepath=off -C $Root ls-files)
    }
    if ($LASTEXITCODE -ne 0) { throw "git couldn't list the files to check." }
    $TrackedFiles = @($TrackedFiles | Where-Object { $_ })

    if ($Script:StagedOnly) {
        $stale = @(Get-EditedSinceStaged)
        if ($stale.Count -gt 0) {
            Write-Host "  x changed after they were staged, so the commit isn't what would be checked:" -ForegroundColor Red
            foreach ($s in $stale) { Write-Host "      $s" -ForegroundColor Red }
            Write-Host "    Stage them again with git add." -ForegroundColor Red
            exit 1
        }
    }

    Invoke-Step "no inline suppressions" { Test-NoSuppressions }
    Invoke-Step "no nested lint config" { Test-NoNestedConfig }
    Invoke-Step "nothing that emails anybody" { Test-NoMail }
    Invoke-Step "no attribution in tracked files" {
        Invoke-Native "powershell.exe" @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
            (Join-Path $PSScriptRoot "check-attribution.ps1"), "-Files")
    }
    Invoke-Step "windows is the only target" { Test-WindowsOnly }
    Invoke-Step "no foreign names" { Test-NoForeignNames }
    Invoke-Step "no host outside the allowlist" { Test-NoNewHosts }
    Invoke-Step "nothing can update itself" { Test-NoSelfUpdate }
    Invoke-Step "encodings" { Test-Encodings }
    Invoke-Step "ruff (lint + format)" { Invoke-Ruff }
    Invoke-Step "mypy" { Invoke-Mypy }
    Invoke-Step "PSScriptAnalyzer" { Invoke-ScriptAnalyzerCheck }
    Invoke-Step "PowerShell formatting" { Test-PowerShellFormat }
    Invoke-Step "markdownlint" { Invoke-Markdownlint }
    Invoke-Step "yamllint" { Invoke-Yamllint }
    Invoke-Step "typos" { Invoke-Typos }
    Invoke-Step "shellcheck (hook shims)" { Invoke-Shellcheck }
    Invoke-Step "vulture (dead code)" { Invoke-Vulture }
    Invoke-Step "rust format" { Invoke-CargoFormat }
    if (-not $Script:StagedOnly) {
        Invoke-Step "module self-checks" { Invoke-SelfChecks }
        Invoke-Step "clippy" { Invoke-Clippy }
        Invoke-Step "rust tests and snapshots" { Invoke-CargoTest }
        Invoke-Step "rustdoc" { Invoke-CargoDoc }
        Invoke-Step "cargo deny" { Invoke-CargoDeny }
        Invoke-Step "dependency advisories" { Invoke-PipAudit }
    }
    Invoke-Step "comment strip round-trip" { Test-StripRoundTrip }
    Invoke-Step "gitleaks (worktree + history)" { Invoke-Gitleaks }
    Invoke-Step "secrets (project patterns)" { Test-Secrets }
    Invoke-Step "VERSION agrees with runtime.json" { Invoke-Verifier "verify-version.ps1" }
    Invoke-Step "requirements.txt is fully pinned" { Invoke-Verifier "verify-requirements-lock.ps1" }
    Invoke-Step "startup path installs nothing" { Invoke-Verifier "verify-no-runtime-installs.ps1" }
}
finally { [Console]::OutputEncoding = $codePage }

Write-Host ""
if ($Failed.Count -gt 0) {
    Write-Host "FAILED: $($Failed -join ', ')" -ForegroundColor Red
    exit 1
}
if ($Script:StagedOnly) { Write-Host "the staged checks passed, and pre-push runs the rest" -ForegroundColor Green }
else { Write-Host "all checks passed" -ForegroundColor Green }
exit 0
