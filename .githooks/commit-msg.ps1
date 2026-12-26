param([Parameter(Mandatory = $true)][string]$MessageFile)

# Rejects a commit message that breaks this repository's conventions. It runs
# before the commit exists, so a bad message is never written and never has to
# be rewritten.
#
#   1. no assistant or tool attribution anywhere in the message, comment lines
#      included (`--cleanup=verbatim` keeps them, so stripping them before the
#      scan would leak)
#   2. nobody's address in the text
#   3. a Conventional Commits subject
#   4. subject <= 72 characters, no trailing full stop

$ErrorActionPreference = "Stop"

if ($env:OVERSEER_SKIP_HOOKS -eq "1") { exit 0 }

# git writes UTF-8, and PowerShell reads it in the console's old code page. The
# console belongs to the terminal, so it gets that code page back.
$codePage = [Console]::OutputEncoding
try {
    [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false
    $Root = (& git rev-parse --show-toplevel).Trim()
    $comment = (& git config --get core.commentChar)
}
finally { [Console]::OutputEncoding = $codePage }
. (Join-Path $Root "scripts\common.ps1")

function Deny([string]$Reason, [string[]]$Detail) {
    Write-Host ""
    Write-Host "Commit rejected: $Reason" -ForegroundColor Red
    Write-Host ""
    foreach ($d in $Detail) { Write-Host "  $d" }
    Write-Host ""
    exit 1
}

$raw = [System.IO.File]::ReadAllText($MessageFile)

if (-not $comment -or $comment -eq "auto") { $comment = "#" }
$scissors = [regex]::Escape($comment) + ' -{6,} >8 -{6,}'
$lines = @($raw -split "`r?`n")
for ($i = 0; $i -lt $lines.Count; $i++) {
    if ($lines[$i] -match $scissors) { $lines = @($lines[0..([Math]::Max($i - 1, 0))]); break }
}
$full = ($lines -join "`n")

$scanFile = Join-Path $env:TEMP ("vg-msg-" + [Guid]::NewGuid().ToString("N") + ".txt")
[System.IO.File]::WriteAllText($scanFile, $full)
try {
    & powershell -NoProfile -ExecutionPolicy Bypass -File `
    (Join-Path $Root "scripts\check-attribution.ps1") -Path $scanFile -Label "the commit message"
}
finally { Remove-Item -LiteralPath $scanFile -Force -ErrorAction SilentlyContinue }
if ($LASTEXITCODE -gt 1) { Deny "the commit message couldn't be checked for attribution" @("The reason is above.") }
if ($LASTEXITCODE -ne 0) {
    Deny "the commit message credits a tool or adds a co-author" @(
        "This repository's history is authored by people.",
        "Remove the reference and any co-author trailer, then commit again.")
}

# git writes a contributor's address into the comments, and takes those out itself.
if ($address = Find-Address (($lines | Where-Object { -not $_.StartsWith($comment) }) -join "`n")) {
    Deny "the commit message holds the address $address" @("Take it out, then commit again.")
}

$subject = ""
foreach ($line in $lines) {
    if ($line.StartsWith($comment)) { continue }
    if (-not $line.Trim()) { continue }
    $subject = $line
    break
}
if (-not $subject) { Deny "the commit message is empty" @() }
# The next autosquash rebase takes these off, and pre-push stops a commit that still has one.
$subject = $subject -creplace '^((fixup|squash|amend)! )+', ''

$types = "build|chore|ci|docs|feat|fix|perf|refactor|revert|style|test"
if ($subject -notmatch "^($types)(\([a-z0-9._/-]+\))?!?: .+") {
    Deny "the subject isn't a Conventional Commits subject" @(
        "Format: <type>(<optional scope>): <description>",
        "Types:  $($types -replace '\|', ', ')",
        "Got:    $subject")
}
if ($subject.Length -gt 72) {
    Deny "the subject is $($subject.Length) characters and the limit is 72" @("Got: $subject")
}
if ($subject.EndsWith(".")) {
    Deny "the subject can't end with a full stop" @("Got: $subject")
}

exit 0
