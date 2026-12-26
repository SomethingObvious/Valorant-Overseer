# git calls this with up to three arguments: the message file, where the
# message came from, and a commit sha when amending. All three have to be
# accepted, or PowerShell refuses the call and the commit dies on a positional
# parameter error.
param(
    [Parameter(Mandatory = $true, Position = 0)][string]$MessageFile,
    [Parameter(ValueFromRemainingArguments = $true)][string[]]$GitArgs = @()
)

$ErrorActionPreference = "Stop"

if ($env:OVERSEER_SKIP_HOOKS -eq "1") { exit 0 }
if (-not (Test-Path -LiteralPath $MessageFile)) { exit 0 }

if ($GitArgs.Count -gt 0 -and @('merge', 'squash') -contains $GitArgs[0]) { exit 0 }

# git writes UTF-8, and PowerShell reads it in the console's old code page. The
# console belongs to the terminal, so it gets that code page back.
$codePage = [Console]::OutputEncoding
try {
    [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false
    # A linked worktree has its own git folder, and the list is in the one it shares.
    $PatternFile = Join-Path (& git rev-parse --path-format=absolute --git-common-dir).Trim() "info\banned-patterns.txt"
    $comment = (& git config --get core.commentChar)
}
finally { [Console]::OutputEncoding = $codePage }
if (-not (Test-Path -LiteralPath $PatternFile)) { exit 0 }

$patterns = @(
    Get-Content -LiteralPath $PatternFile -Encoding UTF8 |
        ForEach-Object { $_.Trim() } |
        Where-Object { $_ -and -not $_.StartsWith("#") }
)
if ($patterns.Count -eq 0) { exit 0 }

$raw = [System.IO.File]::ReadAllText($MessageFile)
$lines = @($raw -split "`r?`n")

if (-not $comment -or $comment -eq "auto") { $comment = "#" }
$scissors = [regex]::Escape($comment) + " -{6,} >8 -{6,}"
$cut = $lines.Count
for ($i = 0; $i -lt $lines.Count; $i++) {
    if ($lines[$i] -match $scissors) { $cut = $i; break }
}

$trailerShape = "^\s*[A-Za-z][A-Za-z0-9-]*:\s*\S"
$bareUrl = "^\s*https?://\S+\s*$"

# A subject like "docs: ..." has the shape of a trailer too, and git skips the
# blank lines and comments above it. No commit type has a hyphen, so a first line
# with one before its colon is a trailer that git commit --trailer put there.
$subject = 0
while ($subject -lt $cut -and (-not $lines[$subject].Trim() -or $lines[$subject].StartsWith($comment))) { $subject++ }
if ($subject -lt $cut -and $lines[$subject] -match "^[A-Za-z]+-[A-Za-z0-9-]*:") { $subject = -1 }

$head = @()
$removed = 0
for ($i = 0; $i -lt $cut; $i++) {
    $line = $lines[$i]
    $shaped = $i -gt $subject -and (($line -match $trailerShape) -or ($line -match $bareUrl))
    $attributed = $false
    if ($shaped) {
        foreach ($pattern in $patterns) {
            if ($line -imatch $pattern) { $attributed = $true; break }
        }
    }
    if ($attributed) { $removed++ } else { $head += $line }
}

if ($removed -eq 0) { exit 0 }

while ($head.Count -gt 0 -and [string]::IsNullOrWhiteSpace($head[$head.Count - 1])) {
    $head = @($head | Select-Object -SkipLast 1)
}

$tail = @()
if ($cut -lt $lines.Count) { $tail = @($lines[$cut..($lines.Count - 1)]) }
$out = (@($head) + $tail) -join "`n"
if (-not $out.EndsWith("`n")) { $out = $out + "`n" }
[System.IO.File]::WriteAllText($MessageFile, $out)

$word = "lines"
if ($removed -eq 1) { $word = "line" }
Write-Host "  Removed $removed attribution $word. .githooks/prepare-commit-msg.ps1 says why."
exit 0
