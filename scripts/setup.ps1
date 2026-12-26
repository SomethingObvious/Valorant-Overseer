# Developer setup: hooks, merge policy, identity, and tools. It is safe to run again.

$ErrorActionPreference = "Stop"

. (Join-Path $PSScriptRoot "common.ps1")

Step "Installing git hooks"
& git -C $Root config core.hooksPath .githooks
Ok "git now runs the hooks in .githooks (pre-commit, commit-msg, pre-push)"

Step "Setting the merge policy"
& git -C $Root config pull.rebase true
& git -C $Root config rebase.autoStash true
& git -C $Root config rebase.autosquash true
& git -C $Root config merge.ff only
& git -C $Root config branch.autoSetupRebase always
& git -C $Root config commit.cleanup strip
Ok "Rebase, never merge, and fast-forward only."

# The hooks of an old version don't check who commits, so the clone has to be right itself.
Step "Setting who commits"
foreach ($key in "name", "email") {
    $value = (& git config --file (Join-Path $Root ".githooks\policy") --get "overseer.$key")
    if (-not $value) { Fail ".githooks\policy has no $key."; exit 1 }
    & git -C $Root config "user.$key" $value
}
Ok "Commits in this clone are made as .githooks\policy says."

Step "Checking tools"
# Every one of these is a fatal step in lint.ps1, so a missing one is a
# missing check rather than a degraded run.
$missing = @()
foreach ($tool in "ruff", "mypy", "yamllint", "pip-audit", "typos", "gitleaks",
    "vulture", "shellcheck", "markdownlint-cli2") {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) { $missing += $tool }
}
foreach ($tool in "cargo", "cargo-deny") {
    if (Get-Command $tool -ErrorAction SilentlyContinue) { continue }
    if (-not (Test-Path (Join-Path $env:USERPROFILE ".cargo\bin\$tool.exe"))) { $missing += $tool }
}
if (-not (Get-Module -ListAvailable PSScriptAnalyzer)) { $missing += "PSScriptAnalyzer" }
if (-not (Test-Path $VenvPy)) { $missing += ".venv (run install.bat)" }
$info = Join-Path (& git -C $Root rev-parse --path-format=absolute --git-common-dir).Trim() "info"
foreach ($list in "banned-patterns.txt", "foreign-names.txt") {
    if (-not (Test-Path -LiteralPath (Join-Path $info $list))) { $missing += "$list (yours to write, one pattern a line, in $info)" }
}

if ($missing.Count -gt 0) {
    Warn "Missing: $($missing -join ', ')"
    Write-Host ""
    Write-Host "  pip install ruff==0.15.14 mypy==2.1.0 yamllint==1.38.0 pip-audit vulture" -ForegroundColor Gray
    Write-Host "  npm install -g markdownlint-cli2@0.23.2" -ForegroundColor Gray
    Write-Host "  Install-Module PSScriptAnalyzer -Scope CurrentUser" -ForegroundColor Gray
    Write-Host "  winget install gitleaks.gitleaks   # or the release zip from github.com/gitleaks" -ForegroundColor Gray
    Write-Host "  winget install crate-ci.typos      # or cargo install typos-cli" -ForegroundColor Gray
    Write-Host "  winget install koalaman.shellcheck" -ForegroundColor Gray
    Write-Host "  winget install Rustlang.Rustup" -ForegroundColor Gray
    Write-Host "  cargo install cargo-deny" -ForegroundColor Gray
    Write-Host "  install.bat" -ForegroundColor Gray
    Write-Host ""
    exit 1
}

Ok "Ready. Run scripts\lint.ps1 next."
exit 0
