param([string]$Remote = "origin")

# The rebase and squash policy, enforced rather than documented.
#
#   1. never push a branch that is behind the base branch, rebase, always
#   2. never push a merge commit, since history here is linear
#   3. no more commits in one push than .githooks/policy allows
#   4. no banned attribution in any commit being pushed, author or committer,
#      nor in an annotated tag or the name of a branch or tag on either side
#   5. every commit is committed under the name and address in the policy, and
#      authored by them or by a contributor this clone's git config names with
#      overseer.author, kept out of the tree since no address may be in it, and
#      no message holds anybody's address
#   6. no commit adds or changes a file the excludes keep on this machine
#   7. no commit is still waiting for an autosquash rebase
#   8. the full lint suite passes on exactly the commit being pushed
#
# A tag brings its commits along, so they are held to the same rules.
#
# OVERSEER_SKIP_HOOKS=1 skips the lint for a genuine emergency, and prints
# that it did. The rest always runs, since what it stops can only be taken
# back off the remote by rewriting history.

$ErrorActionPreference = "Stop"

# git writes UTF-8, and PowerShell reads it in the console's old code page. The
# console belongs to the terminal, so it gets that code page back.
$codePage = [Console]::OutputEncoding
$inputPage = [Console]::InputEncoding
try {
    [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false
    # Where the input code page is UTF-8, as in Git Bash, PowerShell would put a
    # byte-order mark before the first name it pipes to git.
    [Console]::InputEncoding = New-Object System.Text.UTF8Encoding $false

    # A push sends the original of a commit that git replace covers, so that is what gets read.
    $env:GIT_NO_REPLACE_OBJECTS = "1"

    $Root = (& git rev-parse --show-toplevel).Trim()
    . (Join-Path $Root "scripts\common.ps1")
    $Scan = Join-Path $Root "scripts\check-attribution.ps1"

    function Get-Policy([string]$Key, [string]$Fallback) {
        $value = (& git config --get "overseer.$Key")
        if ($LASTEXITCODE -ne 0 -or -not $value) {
            $value = (& git config --file (Join-Path $Root ".githooks\policy") --get "overseer.$Key")
        }
        if ($LASTEXITCODE -ne 0 -or -not $value) { return $Fallback }
        return $value.Trim()
    }

    $MaxCommits = [int](Get-Policy "maxCommits" "5")
    $BaseBranch = Get-Policy "baseBranch" "main"
    $Name = (& git config --file (Join-Path $Root ".githooks\policy") --get overseer.name).Trim()
    $Email = (& git config --file (Join-Path $Root ".githooks\policy") --get overseer.email).Trim()
    $SetIdentity = @("  git config user.name $Name", "  git config user.email $Email")

    function Deny([string]$Reason, [string[]]$Detail) {
        Write-Host ""
        Write-Host "Push rejected: $Reason" -ForegroundColor Red
        Write-Host ""
        foreach ($d in $Detail) { Write-Host "  $d" }
        Write-Host ""
        exit 1
    }

    # A git that fails prints nothing, which would read as nothing to check.
    function Get-GitLines([string[]]$Arguments) {
        $out = @(& git -c log.showSignature=false @Arguments)
        if ($LASTEXITCODE -ne 0) {
            Deny "git couldn't read what is being pushed, so it couldn't be checked" @(
                "If the branch moved on the remote, fetch and look at it first:",
                "  git fetch $RemoteName")
        }
        return $out
    }

    function Test-Attribution([string]$Text, [string]$Label) {
        $file = Join-Path $env:TEMP ("vg-scan-" + [Guid]::NewGuid().ToString("N") + ".txt")
        [System.IO.File]::WriteAllText($file, $Text)
        try {
            & powershell -NoProfile -ExecutionPolicy Bypass -File $Scan -Path $file -Label $Label | Out-Host
        }
        finally { Remove-Item -LiteralPath $file -Force -ErrorAction SilentlyContinue }
        if ($LASTEXITCODE -gt 1) { Deny "$Label couldn't be checked for attribution" @("The reason is above.") }
        return ($LASTEXITCODE -eq 0)
    }

    $Zero = "0000000000000000000000000000000000000000"

    # The empty refmap leaves the tracking branch alone, because a bare
    # --force-with-lease compares the remote with it. The base is used by its hash,
    # since a tag or a local branch can be named origin/main too.
    $upstream = ""
    $RemoteName = $Remote
    $BaseName = "$Remote/$BaseBranch"
    # git passes the URL of a remote without a name, and it can hold a token.
    $named = @(& git remote) -contains $Remote
    if (-not $named) { $RemoteName, $BaseName = "<url>", "FETCH_HEAD" }
    Invoke-Quietly { & git fetch --quiet --no-tags --refmap= $Remote "refs/heads/$BaseBranch" 2>$null }
    if ($LASTEXITCODE -eq 0) { $upstream = @(Get-GitLines @("rev-parse", "--verify", "FETCH_HEAD^{commit}"))[0] }
    else {
        Invoke-Quietly { & git ls-remote --exit-code $Remote "refs/heads/$BaseBranch" 2>$null | Out-Null }
        # 2 means that the remote answered and has no such branch.
        if ($LASTEXITCODE -ne 2) {
            Deny "$BaseBranch couldn't be fetched, so the push couldn't be compared with it" @("See why with:  git fetch $RemoteName $BaseBranch")
        }
        $BaseName = $BaseBranch
    }

    $stdin = New-Object System.IO.StreamReader([Console]::OpenStandardInput(), (New-Object System.Text.UTF8Encoding $false))
    $Pushed = @()
    foreach ($line in ($stdin.ReadToEnd() -split "`r?`n")) {
        $parts = @($line -split '\s+' | Where-Object { $_ })
        if ($parts.Count -lt 4) { continue }
        $localRef, $localSha, $remoteRef, $remoteSha = $parts[0], $parts[1], $parts[2], $parts[3]
        if ($localSha -eq $Zero) { continue }   # branch deletion

        foreach ($ref in (@($localRef, $remoteRef) | Select-Object -Unique)) {
            if (-not (Test-Attribution $ref "the name $ref")) {
                Deny "the name $ref contains a banned attribution" @("Rename a branch with:  git branch -m <new-name>")
            }
        }

        $isTag = $remoteRef -like "refs/tags/*"
        # A tag can point at another tag, and all of them are pushed.
        while (($kind = @(Get-GitLines @("cat-file", "-t", $localSha))[0]) -eq "tag") {
            $tag = @(Get-GitLines @("cat-file", "tag", $localSha))
            if (-not (Test-Attribution ($tag -join "`n") "the tag being pushed")) {
                Deny "the tag being pushed contains a banned attribution" @()
            }
            $header, $message = ($tag -join "`n") -split "`n`n", 2
            if ($header -match '(?m)^tagger (.*) <([^<>]*)>' -and ($Matches[1] -cne $Name -or $Matches[2] -ne $Email)) {
                Deny "the tag $localSha was made as $($Matches[1]) <$($Matches[2])>" (@(
                        "Every tag here is made as $Name <$Email>. Set it, delete the tag, and make it again on the commit:") + $SetIdentity)
            }
            if ($address = Find-Address $message) { Deny "the text of the tag being pushed holds the address $address" @() }
            $localSha = ($tag[0] -split " ")[1]
        }
        if ($kind -ne "commit") { Deny "$localRef is a $kind and not a commit, so it can't be checked" @() }

        $pushingBase = ($remoteRef -eq "refs/heads/$BaseBranch")

        if ($upstream -and -not $pushingBase -and -not $isTag) {
            & git merge-base --is-ancestor $upstream $localSha
            if ($LASTEXITCODE -ne 0) {
                $behind = (& git rev-list --count "$localSha..$upstream").Trim()
                Deny "the branch is $behind commit(s) behind $BaseName" @(
                    "Policy is to rebase, never merge:",
                    "  git fetch $RemoteName $BaseBranch && git rebase $BaseName")
            }
        }

        # What is on the base branch already isn't part of this push, even after a rebase onto it.
        $range = @($localSha)
        # git never replaces a tag that is here with the remote's, so the remote's old one
        # can be unknown. An unknown commit on a branch means that somebody else moved it.
        if ($isTag) { Invoke-Quietly { & git cat-file -e $remoteSha 2>$null } }
        if ($remoteSha -ne $Zero -and -not ($isTag -and $LASTEXITCODE -ne 0)) { $range += "^$remoteSha" }
        if ($upstream -and -not $pushingBase) { $range += "^$upstream" }
        # A tag sends nothing that another branch on the remote has already. The remote
        # is asked, because a tracking branch here can outlive the branch it follows.
        if ($isTag) {
            foreach ($tip in @(Get-GitLines @("ls-remote", "--heads", $Remote))) {
                $tipSha = ($tip -split "\s")[0]
                Invoke-Quietly { & git cat-file -e $tipSha 2>$null }
                if ($LASTEXITCODE -eq 0) { $range += "^$tipSha" }
            }
        }

        $commits = @(Get-GitLines (@("rev-list") + $range) | Where-Object { $_ })
        if ($commits.Count -eq 0) { continue }
        $Pushed += $localSha

        $merges = @(Get-GitLines (@("rev-list", "--merges") + $range) | Where-Object { $_ })
        if ($merges.Count -gt 0) {
            Deny "this push contains merge commits" @(
                "History is linear here. Rebase instead:",
                "  git rebase $BaseName")
        }

        if ($commits.Count -gt $MaxCommits) {
            Deny "this push has $($commits.Count) commits and the limit is $MaxCommits" @(
                "Squash to the fewest commits that still read as a coherent story:",
                "  git rebase -i $BaseName",
                "Raise the limit only with a reason: git config overseer.maxCommits N")
        }

        $unsquashed = @(Get-GitLines (@("log", "--format=%h %s") + $range) | Where-Object { $_ -cmatch '^\S+ (fixup|squash|amend)! ' })
        if ($unsquashed.Count -gt 0) {
            Deny "a commit being pushed is still waiting to be squashed" (
                @($unsquashed | ForEach-Object { "  $_" }) + @(
                    "Squash it into the commit it fixes:",
                    "  git rebase -i --autosquash $BaseName"))
        }

        $authors = @($Email) + @(& git config --local --get-all overseer.author | ForEach-Object { $_.Trim() })
        $people = @(Get-GitLines (@("log", "--format=%h%x09%an%x09%ae%x09%cn%x09%ce") + $range))
        $unknown = @($people | Where-Object {
                $null, $by, $address = $_ -split "`t"
                $authors -notcontains $address[0] -or ($address[0] -eq $Email -and $by -cne $Name)
            })
        $strangers = @($people | Where-Object {
                $committer = ($_ -split "`t")[-2, -1]
                $unknown -contains $_ -or $committer[0] -cne $Name -or $committer[1] -ne $Email
            })
        if ($strangers.Count -gt 0) {
            $remake = @("  git rebase -r --exec 'git commit --amend --no-edit' $BaseName")
            if ($unknown.Count -gt 0) {
                $remake = @("  git rebase -r --exec 'git commit --amend --no-edit --reset-author' $BaseName",
                    "That makes you the author. For somebody else's work, accept their address instead:",
                    "  git config --add overseer.author <address>")
            }
            Deny "a commit being pushed isn't committed as $Name <$Email> by an author the policy names" (
                @($strangers | ForEach-Object { "  $_" }) + @("Fix the identity, then remake the commits:") + $SetIdentity + $remake)
        }

        # NUL-separated both ways, since PowerShell ends every line it pipes to a
        # native command with CRLF and git would look up "notes.md`r".
        $touched = @(Get-GitLines (@("-c", "core.quotepath=off", "log", "--format=", "--name-only", "--diff-filter=ACMRT") + $range) |
                Where-Object { $_ } | Sort-Object -Unique)
        $OutputEncoding = New-Object System.Text.UTF8Encoding $false
        $local = @()
        if ($touched.Count -gt 0) {
            $local = @(((($touched -join "`0") + "`0") | & git -C $Root check-ignore --no-index -z --stdin) -split "`0" |
                    Where-Object { $_.Trim() })
            # 1 means that nothing is ignored.
            if ($LASTEXITCODE -gt 1) { Deny "git check-ignore failed, so the files being pushed couldn't be checked" @() }
        }
        if ($local.Count -gt 0) {
            Deny "a commit being pushed adds files the excludes keep on this machine" (
                @($local | ForEach-Object { "  $_" }) + @(
                    "Take them out of every commit in the push.",
                    "They stay on disk with:  git rm -r --cached <path>"))
        }

        $text = (Get-GitLines (@("log", "--format=%B%n%an%n%ae%n%cn%n%ce") + $range)) -join "`n"
        if (-not (Test-Attribution $text "a commit being pushed")) {
            Deny "a commit being pushed contains a banned attribution" @(
                "Rewrite the history before pushing:",
                "  git rebase -i $BaseName")
        }
        if ($address = Find-Address ((Get-GitLines (@("log", "--format=%B") + $range)) -join "`n")) {
            Deny "the message of a commit being pushed holds the address $address" @(
                "Take it out of the message:",
                "  git rebase -i $BaseName")
        }
    }

    if ($Pushed.Count -eq 0) {
        Write-Host "Nothing new is being pushed, so there is nothing to lint." -ForegroundColor White
        exit 0
    }

    if ($env:OVERSEER_SKIP_HOOKS -eq "1") {
        Write-Host "! OVERSEER_SKIP_HOOKS is set, so the lint before the push was skipped" -ForegroundColor Yellow
        exit 0
    }

    # The lint reads the files on disk, so they have to be the ones being pushed.
    $headSha = @(Get-GitLines @("rev-parse", "HEAD"))[0]
    if (@($Pushed | Where-Object { $_ -ne $headSha }).Count -gt 0) {
        Deny "a commit being pushed isn't the one checked out, so the lint can't check it" @(
            "Check it out, then push:  git switch <branch>")
    }
    $changed = @(Get-GitLines @("-c", "core.quotepath=off", "-C", $Root, "status", "--porcelain", "--untracked-files=normal"))
    if ($changed.Count -gt 0) {
        Deny "the files on disk differ from the commit, so the lint can't check it" (
            @($changed | ForEach-Object { "  $_" }) + @("Commit them, or put them aside with:  git stash -u"))
    }

    Write-Host "Running the full lint before the push." -ForegroundColor White
    & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $Root "scripts\lint.ps1")
    exit $LASTEXITCODE
}
finally {
    [Console]::OutputEncoding = $codePage
    [Console]::InputEncoding = $inputPage
}
