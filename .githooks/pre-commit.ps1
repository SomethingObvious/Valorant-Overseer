# Fast checks on staged content only. Anything slow belongs in pre-push.

$ErrorActionPreference = "Stop"

# git writes UTF-8, and PowerShell reads it in the console's old code page. The
# console belongs to the terminal, so it gets that code page back.
$codePage = [Console]::OutputEncoding
try {
    [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false

    $root = (& git rev-parse --show-toplevel).Trim()

    function Deny([string]$Reason, [string[]]$Detail) {
        Write-Host ""
        Write-Host "Commit rejected: $Reason" -ForegroundColor Red
        Write-Host ""
        foreach ($d in $Detail) { Write-Host "  $d" }
        Write-Host ""
        exit 1
    }

    $name = (& git config --file (Join-Path $root ".githooks\policy") --get overseer.name).Trim()
    $email = (& git config --file (Join-Path $root ".githooks\policy") --get overseer.email).Trim()
    # An amended commit keeps its author, who may be a contributor pre-push accepts.
    $authors = @($email) + @(& git config --local --get-all overseer.author | ForEach-Object { $_.Trim() })
    foreach ($who in "GIT_AUTHOR_IDENT", "GIT_COMMITTER_IDENT") {
        $ident = (& git var $who)
        $allowed = @($email)
        if ($who -eq "GIT_AUTHOR_IDENT") { $allowed = $authors }
        if ($ident -notmatch '^(.*) <([^<>]*)>' -or $allowed -notcontains $Matches[2] -or
            ($Matches[2] -eq $email -and $Matches[1] -cne $name)) {
            Deny "the commit would be made as $($ident -replace '>.*$', '>')" @(
                "Every commit here is authored and committed as $name <$email>.",
                "  git config user.name $name",
                "  git config user.email $email")
        }
    }

    $local = @(& git -c core.quotepath=off -C $root ls-files --cached --ignored --exclude-standard)
    if ($LASTEXITCODE -ne 0) { Deny "git ls-files failed, so the staged files couldn't be checked" @() }
    if ($local.Count -gt 0) {
        Deny "files that are excluded from the repository are staged" (
            @($local | ForEach-Object { "  $_" }) + @("Take them out and keep them on disk:  git rm -r --cached <path>"))
    }

    if ($env:OVERSEER_SKIP_HOOKS -eq "1") {
        Write-Host "! OVERSEER_SKIP_HOOKS is set, so the pre-commit checks were skipped" -ForegroundColor Yellow
        exit 0
    }

    & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $root "scripts\lint.ps1") -Staged
    exit $LASTEXITCODE
}
finally { [Console]::OutputEncoding = $codePage }
