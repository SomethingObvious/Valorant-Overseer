param(
    [switch]$RemoveData
)

. (Join-Path $PSScriptRoot "common.ps1")

function Test-Link([string]$Path) {
    return (Get-Item -LiteralPath $Path -Force -ErrorAction SilentlyContinue).LinkType -in "Junction", "SymbolicLink"
}

# Deletes a file or a folder. rd removes a junction or a link without going
# into it, where Remove-Item -Recurse in Windows PowerShell 5.1 follows one
# and empties whatever it points at.
function Remove-Entry([string]$Path) {
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction SilentlyContinue
    if (-not $item) { return }
    if ($item.PSIsContainer) { Invoke-Quietly { & cmd.exe /d /c rd /s /q "`"$Path`"" 2>&1 | Out-Null } }
    else { try { $item.Attributes = [IO.FileAttributes]::Normal; $item.Delete() } catch { } }
}

# An antivirus scan can hold a file for a moment, so what is still there after
# the first pass is tried again for two seconds.
function Remove-Entries([string[]]$Paths) {
    $until = $null
    while ($true) {
        foreach ($path in $Paths) { Remove-Entry $path }
        $Paths = @($Paths | Where-Object { Test-Path -LiteralPath $_ })
        if (-not $until) { $until = [DateTime]::UtcNow.AddSeconds(2) }
        if ($Paths.Count -eq 0 -or [DateTime]::UtcNow -gt $until) { return }
        Start-Sleep -Milliseconds 200
    }
}

function Remove-AppFiles([string[]]$Files) {
    Remove-Entries $Files
    $code = @($Files | Where-Object { $_.EndsWith(".py") } | Split-Path -Parent | Select-Object -Unique)
    $folders = @($Files | ForEach-Object { Get-FoldersAbove $_ } | Select-Object -Unique | Sort-Object Length -Descending)
    foreach ($dir in $folders) {
        if ($code -contains $dir) { Remove-Entry (Join-Path $dir "__pycache__") }
        Remove-EmptyFolder $dir
    }
}

# A drive, or a folder that Windows and other programs count on.
function Test-SharedFolder {
    $known = @(
        $env:USERPROFILE, $env:APPDATA, $env:LOCALAPPDATA, "$env:LOCALAPPDATA\Programs", "$env:USERPROFILE\Downloads",
        $env:TEMP, $env:SystemRoot, $env:ProgramFiles, ${env:ProgramFiles(x86)},
        [Environment]::GetFolderPath("Desktop"), [Environment]::GetFolderPath("MyDocuments")
    ) | Where-Object { $_ } | ForEach-Object { $_.TrimEnd('\') }
    return @($Roots | Where-Object { $known -contains $_ -or $_ -eq [IO.Path]::GetPathRoot($_) }).Count -gt 0
}

# Whatever opens this copy, and the app's own shortcuts that open nothing.
function Remove-Shortcuts {
    $ws = New-Object -ComObject WScript.Shell
    $ours = @("Valorant Overseer.lnk", "Valorant Overseer (terminal).lnk")
    $opens = @($Roots | ForEach-Object { "$_\overseer.exe", "$_\overseer-setup.exe", "$_\start.bat", "$_\install.bat" })
    $removed = 0
    $pinned = "$env:APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"
    foreach ($dir in @(Get-ShortcutFolders) + $pinned) {
        if (-not (Test-Path -LiteralPath $dir)) { continue }
        foreach ($lnk in Get-ChildItem -LiteralPath $dir -Filter "*.lnk" -Force -ErrorAction SilentlyContinue) {
            $target = try { $ws.CreateShortcut($lnk.FullName).TargetPath } catch { "" }
            $dead = $ours -contains $lnk.Name -and -not ($target -and (Test-Path -LiteralPath $target))
            if (-not $dead -and $opens -notcontains $target) { continue }
            Remove-Item -LiteralPath $lnk.FullName -Force -ErrorAction SilentlyContinue
            if (Test-Path -LiteralPath $lnk.FullName) { Warn "Couldn't remove the shortcut $($lnk.FullName). Delete it yourself." }
            else { $removed++ }
        }
    }
    Ok "Removed $removed shortcut$(if ($removed -ne 1) { 's' })."
}

function Show-Some([string[]]$Paths) {
    $Paths | Select-Object -First 10 | ForEach-Object { Note $_ }
    if ($Paths.Count -gt 10) { Note "$($Paths.Count - 10) more in $Root" }
}

# What is in the folder besides $Known and the folders on the way to it.
function Get-Unlisted([string[]]$Known) {
    $above = @($Known | ForEach-Object {
            $up = @(Get-FoldersAbove $_)
            if (@($up | Where-Object { $Known -contains $_ }).Count -eq 0) { $up }
        } | Select-Object -Unique)
    foreach ($folder in @($Root) + $above) {
        Get-ChildItem -LiteralPath $folder -Force -ErrorAction SilentlyContinue | ForEach-Object FullName |
            Where-Object { $Known -notcontains $_ -and $above -notcontains $_ }
    }
}

# Whether the folder is Overseer's alone. Python's caches and the 2.0 scoreboard
# in tui are its own leftovers.
function Test-OnlyOurs([string[]]$Known) {
    if (Test-SharedFolder) { return $false }
    return @(Get-Unlisted ($Known + (Join-Path $Root "tui")) | Where-Object { (Split-Path -Leaf $_) -ne "__pycache__" }).Count -eq 0
}

# Deletes the files that build-release.ps1 listed and that are still as they
# shipped, and what the app made. Gives back whether anything of it is left.
function Uninstall-Files([bool]$WithData) {
    $list = Join-Path $Root "scripts\shipped.txt"
    $listed = @(if (Test-Path -LiteralPath $list) { Get-ListedFiles (Get-Content -LiteralPath $list -Encoding UTF8) })
    if ($listed.Count -gt 0 -and -not (Test-Linked $list)) { $listed += [pscustomobject]@{ Path = $list; Same = $true } }

    # Setup takes a leftover installed.json for an install, and refuses to put an
    # older version over a newer one.
    $gone = @((Join-Path $OverseerDir "installed.json")) + (Get-SetupZips)
    if (Test-OwnVenv) { $gone += $VenvDir }
    $data = @(".overseer", "lineups", "backend\data", "backend\.env", ".env" | ForEach-Object { Join-Path $Root $_ })

    # Next to other files, a lineups folder or a .env can be the player's or
    # another program's.
    $alone = Test-OnlyOurs (@($listed | ForEach-Object Path) + $gone + $data)
    if ($alone) { $gone += Join-Path $Root "lineups\.cache" }
    if ($WithData) { $gone += if ($alone) { $data } else { $OverseerDir } }
    # What a link leads to is in some other folder, so both stay.
    $gone = @($gone | Where-Object { -not (Test-Link $_) -and -not (Test-Linked $_) })

    $files = @($listed | Where-Object { $_.Same -ne $false } | ForEach-Object Path)
    $changed = @($listed | Where-Object { $_.Same -eq $false } | ForEach-Object Path)
    Remove-AppFiles ($gone + @($listed | Where-Object { $_.Same } | ForEach-Object Path))
    if (-not (Test-SharedFolder)) { Remove-EmptyFolder $Root }
    if (-not (Test-Path -LiteralPath $Root)) { Ok "Deleted $Root."; return $false }

    $stuck = @($files + $gone | Where-Object { Test-Path -LiteralPath $_ })
    $kept = @($data | Where-Object { $gone -notcontains $_ -and (Test-Path -LiteralPath $_) })
    if ($kept.Count -gt 0 -and $WithData) {
        Warn "These can hold files that aren't Overseer's, so they stay. Delete them yourself if you don't need them:"
        Show-Some $kept
    }
    elseif ($kept.Count -gt 0) { Ok "Your notes, lineups, and match history are still in $RealRoot." }
    if ($stuck.Count -gt 0) {
        Warn "These were in use and are still there. Restart, then delete them yourself:"
        Show-Some $stuck
    }
    if ($changed.Count -gt 0) {
        Warn "These aren't as Overseer shipped them, so they stay. Delete them yourself if you don't need them:"
        Show-Some $changed
    }
    if ($listed.Count -eq 0) {
        Warn "scripts\shipped.txt, the list of Overseer's own files, is missing or empty, so they are still in $Root. Delete them yourself."
        return $true
    }
    $rest = @(Get-Unlisted (@($listed.Path) + $stuck + $kept))
    if ($rest.Count -gt 0) {
        Warn "These aren't on the list of what Overseer put there, so they stay:"
        Show-Some $rest
    }
    # Beside the app they are somebody else's, and inside its folders they can be from an older release.
    $unsure = @($rest | Where-Object { $alone -or (Split-Path -Parent $_) -ne $Root })
    return ($stuck + $changed + $unsure).Count -gt 0 -or ($WithData -and $kept.Count -gt 0)
}

Write-Host ""
Write-Host "  OVERSEER UNINSTALL" -ForegroundColor Red
Write-Host "  Removes Valorant Overseer from this PC." -ForegroundColor DarkGray

$maintenanceMutex = $null
$exit = 0
try {
    $maintenanceMutex = New-OverseerMutex "Maintenance" "A Valorant Overseer install is running. Wait for it to finish, then try again."
    $checkout = Test-Path -LiteralPath (Join-Path $Root ".git")
    $python = try { (Read-Manifest).python.version } catch { "" }

    if (-not $RemoveData -and -not $checkout -and (Test-CanPrompt)) {
        $answer = (Read-Host "  Delete your notes, lineups, and match history too? (y/N)").Trim()
        $RemoveData = $answer -match '^(y|yes)$'
    }
    Write-OverseerLog -Log install -Message "uninstall started (v$(Get-AppVersion), removeData=$RemoveData)"

    Step "Closing Valorant Overseer"
    $busy = Close-OfflineHelper
    if ($busy) { throw $busy }
    Stop-RunningApp
    $held = Get-OpenExe "overseer.exe", "overseer-setup.exe", ".venv\Scripts\python.exe", ".venv\Scripts\pythonw.exe"
    if ($held) { throw "$held is still open. Close it, in Task Manager if it runs as administrator, then try again." }
    Ok "Overseer is closed."

    $left = $false
    if ($checkout) { Note "$Root is a copy of the source, so the folder stays. Delete it yourself when you're done with it." }
    else {
        Step "Deleting the app"
        Set-Location -LiteralPath $env:SystemRoot
        [Environment]::CurrentDirectory = $env:SystemRoot
        $left = Uninstall-Files ([bool]$RemoveData)
    }

    # After the files, so that shortcuts under the folder's other name are dead
    # by now, and one that stops partway can be run again from Settings > Apps.
    Step "Removing it from Windows"
    Remove-Shortcuts
    if (-not $checkout) {
        Remove-Entries $OutsideFolders
        Remove-EmptyFolder $OutsideParent
        $still = @($OutsideFolders | Where-Object { Test-Path -LiteralPath $_ })
        if ($still.Count -eq 0) { Ok "Removed what it kept in AppData." }
        else {
            Warn "Couldn't delete all of what it kept in AppData. Restart, then delete it yourself:"
            Show-Some $still
        }
    }
    Unregister-Uninstall
    if ($python) { Note "Python $python stays, since other programs can use it. Remove it from Settings > Apps if nothing else needs it." }
    foreach ($tool in "yt-dlp", "ffmpeg" | Where-Object { Test-ClipTool $_ }) {
        Note "$tool stays too, which setup installs for lineup clips. Remove it from Settings > Apps if nothing else needs it."
    }
    Write-Host ""
    if ($left) { Warn "Not all of Valorant Overseer is gone. What is left is named above." }
    else { Ok "Valorant Overseer is uninstalled." }
}
catch {
    Write-Host ""
    Fail "Uninstall failed: $($_.Exception.Message)"
    # The log would make the folder again.
    if (Test-Path -LiteralPath $OverseerDir) { Write-OverseerLog -Log install -Level ERROR -Message "uninstall failed: $($_.Exception.Message)" }
    $exit = 1
}
finally {
    Close-OverseerMutex $maintenanceMutex
}

if (Test-CanPrompt) { $null = Read-Host "  Press Enter to close" }
exit $exit
