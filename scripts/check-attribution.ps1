param(
    [Parameter(ParameterSetName = "Path", Mandatory = $true)][string]$Path,
    [Parameter(ParameterSetName = "Files", Mandatory = $true)][switch]$Files,
    [string]$Label = "commit message"
)

# The single attribution scanner. commit-msg, pre-push and lint.ps1 all call
# this one file, so the three layers cannot drift apart.
#
#   scripts\check-attribution.ps1 -Path msg.txt   scan one file as a blob
#   scripts\check-attribution.ps1 -Files          scan every tracked file
#
# Text arrives as a file, never as an argument. A commit message is multi-line
# and full of spaces, and `powershell -File script.ps1 -Text $msg` re-parses it
# as a command line, so the fourth word becomes an unknown positional parameter
# and the scan never runs.
#
# Exits 1 and names the offending pattern on a hit, and 2 when it can't check.
#
# Matching is done twice. The first pass runs each pattern line as a regex
# against the text as written. The second runs against a flattened form,
# lowercased with every non-alphanumeric character removed, which defeats
# spacing, punctuation and case tricks. The flattened pass cannot do the job
# alone because it flattens the pattern too, which disarms every line
# containing regex syntax. Homoglyphs are handled separately by rejecting
# Cyrillic and Greek codepoints, since neither belongs in this repository.
#
# An encoded payload (base64, rot13) gets past pattern matching. That ceiling is
# known and accepted.

$ErrorActionPreference = "Stop"

# git writes UTF-8, and PowerShell reads it in the console's old code page. The
# console belongs to the terminal, so it gets that code page back.
$codePage = [Console]::OutputEncoding
try {
    [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false
    $Root = (& git rev-parse --show-toplevel)
    if ($LASTEXITCODE -ne 0) { Write-Host "This isn't a git repository." -ForegroundColor Red; exit 2 }
    $Root = $Root.Trim()
    # A linked worktree has its own git folder, and the list is in the one it shares.
    $gitDir = (& git rev-parse --path-format=absolute --git-common-dir).Trim()
    $tracked = & git -c core.quotepath=off -C $Root ls-files
    if ($LASTEXITCODE -ne 0) { Write-Host "git couldn't list the tracked files." -ForegroundColor Red; exit 2 }
}
finally { [Console]::OutputEncoding = $codePage }
$patternFile = Join-Path $gitDir "info\banned-patterns.txt"
if (-not (Test-Path -LiteralPath $patternFile)) {
    Write-Host "The attribution list is missing. Put it at $patternFile, one pattern a line." -ForegroundColor Red
    exit 2
}

$SelfExempt = '^scripts/check-attribution\.ps1$'

$Patterns = @()
foreach ($line in (Get-Content -LiteralPath $patternFile -Encoding UTF8)) {
    $p = $line.Trim()
    if (-not $p -or $p.StartsWith("#")) { continue }
    $Patterns += $p
}
if ($Patterns.Count -eq 0) {
    Write-Host "The attribution list at $patternFile is empty, so nothing would be checked." -ForegroundColor Red
    exit 2
}

function Convert-Flat([string]$s) {
    return ( -join ($s.ToLowerInvariant().ToCharArray() |
                Where-Object { [char]::IsLetterOrDigit($_) }))
}

# Cyrillic (U+0400-04FF) and Greek (U+0370-03FF) appear in this attack only to
# impersonate Latin letters. Applied to commit messages, refs and tags, where
# those scripts have no business, but not to file contents, in case a comment
# or a map name legitimately carries one.
function Test-Homoglyph([string]$s) {
    return [regex]::IsMatch($s, '[Ѐ-ӿͰ-Ͽ]')
}

function Find-Attribution([string]$label, [string]$text, [switch]$Strict) {
    if ($Strict -and (Test-Homoglyph $text)) {
        Write-Host "$label contains Cyrillic or Greek characters, which are used" -ForegroundColor Red
        Write-Host "here only to impersonate Latin letters. Rewrite it in ASCII." -ForegroundColor Red
        return $true
    }
    $flat = Convert-Flat $text
    foreach ($pattern in $Patterns) {
        $flatPattern = Convert-Flat $pattern
        $hit = [regex]::IsMatch($text, $pattern, 'IgnoreCase')
        if (-not $hit -and $flatPattern) { $hit = $flat.Contains($flatPattern) }
        if ($hit) {
            Write-Host "$label contains a banned attribution pattern: $pattern" -ForegroundColor Red
            return $true
        }
    }
    return $false
}

if ($Files) {
    $bad = $false
    foreach ($rel in $tracked) {
        if ($rel -match $SelfExempt) { continue }
        if (Find-Attribution "the path $rel" $rel) { $bad = $true }
        $full = Join-Path $Root ($rel -replace '/', '\')
        if (-not (Test-Path -LiteralPath $full)) { continue }
        # A PNG trips any byte pattern eventually. Only text is scanned, and
        # "text" means "no NUL in the first 8 KB", the same test git uses.
        $bytes = [System.IO.File]::ReadAllBytes($full)
        if ($bytes.Length -ge 2 -and "$($bytes[0]),$($bytes[1])" -in "255,254", "254,255") {
            Write-Host "$rel is UTF-16, which looks binary and can't be checked. Save it as UTF-8." -ForegroundColor Red
            $bad = $true
            continue
        }
        $probe = [Math]::Min($bytes.Length, 8192)
        $binary = $false
        for ($i = 0; $i -lt $probe; $i++) { if ($bytes[$i] -eq 0) { $binary = $true; break } }
        if ($binary) { continue }
        $content = [System.Text.Encoding]::UTF8.GetString($bytes)
        if (Find-Attribution $rel $content) { $bad = $true }
    }
    if ($bad) { exit 1 }
    exit 0
}

if (-not (Test-Path -LiteralPath $Path)) {
    Write-Host "No such file: $Path" -ForegroundColor Red
    exit 2
}
if (Find-Attribution $Label ([System.IO.File]::ReadAllText($Path)) -Strict) { exit 1 }
exit 0
