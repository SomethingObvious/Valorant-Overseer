# Runs uninstall.ps1 for real on made-up installs under -World. What it would do
# to this PC's processes, registry, and shortcuts is replaced below.
param([string]$Source, [string]$World)

$ErrorActionPreference = "Stop"
# From PowerShell 7 this inherits module folders that Windows PowerShell can't use.
$env:PSModulePath = "$PSHOME\Modules"
$Scripts = "$Source\scripts"
$env:APPDATA = "$World\Roaming"
$env:LOCALAPPDATA = "$World\Local"
$env:TEMP = "$World\Temp"
$env:USERPROFILE = "$World\User"
$env:TEST_LOG = "$World\log.txt"
$Stand = @'

function Stop-RunningApp { Add-Content -LiteralPath $env:TEST_LOG -Value "stopped" }
function Get-ShortcutFolders {
    if ($env:TEST_FAIL) { throw "made up" }
    return @()
}
function Unregister-Uninstall { Add-Content -LiteralPath $env:TEST_LOG -Value "unlisted, folder there: $(Test-Path -LiteralPath $Root)" }
function Test-CanPrompt { return $false }
function Test-ClipTool { return $false }
function Get-Command { return $null }
function Get-ItemProperty { return [pscustomobject]@{ "(default)" = "Q:\Python313" } }
function Get-CimInstance {
    if ($env:TEST_HELPER) {
        [pscustomobject]@{ Name = "pythonw.exe"; CommandLine = "backend\offline_launch.py --helper" }
        [pscustomobject]@{ Name = "RiotClientServices.exe" }
    }
}
'@

function Test-Same($Got, $Want, [string]$What) {
    if ("$Got" -cne "$Want") { Write-Output "FAILED: $What. Got '$Got' and wanted '$Want'." }
}

function New-Install([string]$At) {
    $null = New-Item -ItemType Directory -Force -Path "$At\scripts", "$At\backend", "$At\docs\assets", "$At\.overseer", "$At\.venv"
    $common = [System.IO.File]::ReadAllText("$Scripts\common.ps1") + $Stand
    [System.IO.File]::WriteAllText("$At\scripts\common.ps1", $common, (New-Object System.Text.UTF8Encoding $true))
    Copy-Item -LiteralPath "$Scripts\uninstall.ps1", "$Scripts\close.ps1" -Destination "$At\scripts"
    foreach ($name in "backend\run.py", "docs\assets\icon.png", "README.md", "overseer.exe") { Set-Content -LiteralPath "$At\$name" -Value "shipped" }
    $lines = Get-ChildItem -LiteralPath $At -Recurse -File | ForEach-Object {
        "$((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash) $($_.FullName.Substring($At.Length + 1))"
    }
    Set-Content -LiteralPath "$At\scripts\shipped.txt" -Value $lines -Encoding UTF8
    foreach ($name in ".overseer\installed.json", ".overseer\notes.json", ".venv\x") { Set-Content -LiteralPath "$At\$name" -Value '{"pip": "25.0"}' }
}

function Invoke-Uninstall([string]$At, [string[]]$More) {
    Set-Content -LiteralPath $env:TEST_LOG -Value ""
    $arguments = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "$At\scripts\uninstall.ps1") + $More
    $said = & powershell.exe @arguments | Out-String
    return [pscustomobject]@{ Said = $said; Code = $LASTEXITCODE; Did = (Get-Content -LiteralPath $env:TEST_LOG -Raw).Trim() }
}

$null = New-Item -ItemType Directory -Force -Path "$World\Roaming", "$World\Local", "$World\Temp", "$World\User\Downloads"

# Another copy is in the AppData folder that this one keeps its offline chat in.
$other = "$World\Local\Valorant Overseer"
New-Install $other
$null = New-Item -ItemType Directory -Path "$other\offline"
New-Install "$World\one"
$run = Invoke-Uninstall "$World\one"
Test-Same (Test-Path "$other\.overseer\notes.json") $true -What "another copy's notes stay"
Test-Same (Test-Path "$other\offline") $false -What "the offline chat's folder goes"
Test-Same (Test-Path "$World\one\.overseer\notes.json") $true -What "the notes stay unless they were asked for"
Test-Same (Test-Path "$World\one\backend") $false -What "the app goes"

New-Install "$World\two"
$env:TEST_HELPER = "1"
$run = Invoke-Uninstall "$World\two" "-RemoveData"
$env:TEST_HELPER = ""
Test-Same "$($run.Code) $($run.Did)" "1 " -What "the offline helper stops an uninstall before anything is closed"
Test-Same (Test-Path "$World\two\.venv\x") $true -What "and before anything is deleted"

$held = [System.IO.File]::Open("$World\two\overseer.exe", "Open", "Read", "Read")
$run = Invoke-Uninstall "$World\two" "-RemoveData"
$held.Dispose()
Test-Same "$($run.Code) $(Test-Path "$World\two\backend\run.py")" "1 True" -What "an open window that can't be closed stops it too"

Set-Content -LiteralPath "$World\two\README.md" -Value "the player's own"
Set-Content -LiteralPath "$World\keep.txt" -Value "mine"
$keep = (Get-FileHash -LiteralPath "$World\keep.txt" -Algorithm SHA256).Hash
Add-Content -LiteralPath "$World\two\scripts\shipped.txt" -Value "$keep ..\keep.txt", "$keep a|b", "$keep .overseer"
$run = Invoke-Uninstall "$World\two" "-RemoveData"
Test-Same ((Get-ChildItem -LiteralPath "$World\two" -Force).Name -join ",") "README.md" -What "only a changed file stays"
Test-Same (Test-Path "$World\keep.txt") $true -What "a path outside the folder is never deleted"
Test-Same ($run.Said -match "is uninstalled") $false -What "a changed file is named to the end"

New-Install "$World\three"
$run = Invoke-Uninstall "$World\three" "-RemoveData"
Test-Same (Test-Path "$World\three") $false -What "the folder goes once it's empty"
Test-Same $run.Did "stopped`r`nunlisted, folder there: False" -What "the Apps entry goes last"

# The scan lets go once the deleting has begun and passed it by.
New-Install "$World\scanned"
$scan = [PowerShell]::Create().AddScript({
        param($At)
        # A program that runs in the folder keeps it from being deleted.
        $inside = Start-Process cmd.exe "/d /c pause" -WorkingDirectory $At -WindowStyle Hidden -PassThru
        $held = [System.IO.File]::Open("$At\README.md", "Open", "Read", "Read")
        $until = [DateTime]::UtcNow.AddSeconds(60)
        while ((Test-Path "$At\backend\run.py") -and [DateTime]::UtcNow -lt $until) { Start-Sleep -Milliseconds 20 }
        Start-Sleep -Milliseconds 500
        $held.Dispose()
        while ((Test-Path "$At\README.md") -and [DateTime]::UtcNow -lt $until) { Start-Sleep -Milliseconds 20 }
        Start-Sleep -Milliseconds 500
        $inside.Kill()
    }).AddArgument("$World\scanned")
$scanning = $scan.BeginInvoke()
$run = Invoke-Uninstall "$World\scanned" "-RemoveData"
$null = $scan.EndInvoke($scanning)
$scan.Dispose()
Test-Same (Test-Path "$World\scanned") $false -What "a file and the folder that were held for a moment go too"

New-Install "$World\four"
Remove-Item -LiteralPath "$World\four\scripts\shipped.txt"
$run = Invoke-Uninstall "$World\four"
Test-Same ($run.Said -match "Deleted the app|is uninstalled|didn't put") $false -What "without the list it doesn't say the app is gone"
Test-Same "$($run.Code) $($run.Said -match "missing or empty") $($run.Did -match "unlisted")" "0 True True" -What "without the list the rest is still removed"
Test-Same (Test-Path "$World\four\backend\run.py") $true -What "without the list the app stays"

function Get-Left([string]$At) {
    return (Get-ChildItem -LiteralPath $At -Recurse -Force -File | ForEach-Object { $_.FullName.Substring($At.Length + 1) } | Sort-Object) -join ","
}

function Add-Files([string]$At, [string[]]$Names) {
    foreach ($name in $Names) {
        $null = New-Item -ItemType Directory -Force -Path (Split-Path -Parent "$At\$name")
        Set-Content -LiteralPath "$At\$name" -Value "mine"
    }
}

# What older releases left there doesn't keep the data, and is named if it stays.
New-Install "$World\old"
Add-Files "$World\old" "overseer-setup-1234.zip", "tui\board.py", "backend\data\x", "backend\.env", "lineups\clip.mp4", "backend\__pycache__\run.pyc"
$run = Invoke-Uninstall "$World\old" "-RemoveData"
Test-Same (Get-Left "$World\old") "tui\board.py" -What "the data goes beside an older release's leftovers"
Test-Same ($run.Said -match "tui" -and $run.Said -match "Not all of" -and $run.Said -notmatch "is uninstalled") $true -What "and the leftovers are named"

# A project whose folders have the same names as Overseer's.
New-Install "$World\inside"
$mine = "backend\server.py", "backend\data\x", "backend\.env", ".env", "lineups\clip.mp4"
Add-Files "$World\inside" $mine
$run = Invoke-Uninstall "$World\inside" "-RemoveData"
Test-Same (Get-Left "$World\inside") (($mine | Sort-Object) -join ",") -What "a project's own files stay"
Test-Same ($run.Said -match "server\.py" -and $run.Said -notmatch "is uninstalled") $true -What "and are named"

# This release's installed.json names no pip, so it says nothing about the .venv.
New-Install "$World\theirs"
Set-Content -LiteralPath "$World\theirs\.overseer\installed.json" -Value "{}"
$run = Invoke-Uninstall "$World\theirs" "-RemoveData"
Test-Same "$(Get-Left "$World\theirs") $($run.Said -match "\.venv")" ".venv\x True" -What "a .venv without a mark stays and is named"

# An install that never finished, in the folder that is setup's own.
$default = "$World\Local\Programs\Valorant Overseer"
New-Install $default
Remove-Item -LiteralPath "$default\.overseer\installed.json"
$env:TEST_FAIL = "1"
$run = Invoke-Uninstall $default "-RemoveData"
$env:TEST_FAIL = ""
Test-Same "$($run.Code) $(Test-Path $default)" "1 False" -What "a failure after the files are gone doesn't make the folder again"
if (Test-Path $default) { Write-Output "Left there: $(Get-Left $default). $($run.Said)" }

# A lineups folder can be the player's own wherever Overseer isn't alone.
$downloads = "$World\User\Downloads"
$project = "$World\project"
foreach ($at in $downloads, $project) {
    New-Install $at
    Remove-Item -LiteralPath "$at\.overseer\installed.json"
    $null = New-Item -ItemType Directory -Path "$at\lineups\.cache", "$at\backend\data"
    foreach ($name in "photo.jpg", ".env", "lineups\clip.mp4", "lineups\.cache\x", "backend\data\x", "backend\.env") { Set-Content -LiteralPath "$at\$name" -Value "mine" }
    if ($at -eq $downloads) { Remove-Item -LiteralPath "$at\photo.jpg" }
    $run = Invoke-Uninstall $at "-RemoveData"
    $left = Get-Left $at
    $want = @("photo.jpg", ".env", "lineups\clip.mp4", "lineups\.cache\x", "backend\data\x", "backend\.env", ".venv\x") | Where-Object { $at -ne $downloads -or $_ -ne "photo.jpg" }
    Test-Same $left (($want | Sort-Object) -join ",") -What "in $(Split-Path -Leaf $at) only what Overseer put there goes"
    Test-Same ($run.Said -match "\.venv" -and $run.Said -match "lineups" -and $run.Said -match "backend\\data") $true -What "and what stays is named"
}

# An install that was moved to another drive, with a link in its old place.
New-Install "$World\moved"
$null = New-Item -ItemType Junction -Path "$World\link" -Target "$World\moved"
$run = Invoke-Uninstall "$World\link"
Test-Same (Test-Path "$World\link\.overseer\notes.json") $true -What "the link stays while there are notes behind it"
Test-Same ($run.Said -match "Deleted $([regex]::Escape($World))") $false -What "and it isn't said to be deleted"
New-Install "$World\moved"
$run = Invoke-Uninstall "$World\link" "-RemoveData"
Test-Same "$(Test-Path "$World\link") $(Test-Path "$World\moved")" "False False" -What "the folder and the link go once it's empty"

# Data on another drive stays, and so does the link to it.
New-Install "$World\linked"
$null = New-Item -ItemType Directory -Path "$World\clips"
Set-Content -LiteralPath "$World\clips\a.mp4" -Value "mine"
$null = New-Item -ItemType Junction -Path "$World\linked\lineups" -Target "$World\clips"
$run = Invoke-Uninstall "$World\linked" "-RemoveData"
Test-Same (Test-Path "$World\linked\lineups\a.mp4") $true -What "linked data stays"

# From here on it's what common.ps1 does without a drive, and to a .venv.
$env:TEMP = "Q:\Temp"
$env:TMP = "Q:\Temp"
New-Install "$World\last"
$env:PIP_REQUIRE_VIRTUALENV = "1"
$loaded = try { . "$World\last\scripts\common.ps1"; "yes" } catch { $_.Exception.Message }
Test-Same $loaded "yes" -What "a TEMP on a missing drive stops nothing"
Test-Same $env:PIP_REQUIRE_VIRTUALENV "0" -What "pip runs outside a .venv too"
$env:TEMP = "$World\Temp"
$env:TMP = "$World\Temp"
$choices = try { @(Get-PythonChoices ([pscustomobject]@{ python = [pscustomobject]@{ version = "3.13.17" } })).Count } catch { $_.Exception.Message }
Test-Same $choices 0 -What "a Python on a missing drive is passed over"
$python = @{ Exe = "cmd.exe"; Args = @("/d", "/c", "exit", "1") }
$why = try { New-Venv $python 6>$null } catch { $_.Exception.Message }
Test-Same ($why -match "Couldn't create .venv") $true -What "a .venv beside installed.json is replaced"
Remove-Item -LiteralPath "$World\last\.overseer\installed.json"
Test-Same (Test-OwnVenv) $true -What "the new one is marked before it is filled"
Remove-Item -LiteralPath $VenvMark
Set-Content -LiteralPath "$VenvDir\mine" -Value "mine"
$why = try { New-Venv $python 6>$null } catch { $_.Exception.Message }
Test-Same "$($why -match "didn't make") $(Test-Path "$VenvDir\mine")" "True True" -What "the player's own .venv is refused"

Write-Text $VenvMark $VenvMade
. ([scriptblock]::Create("function Start-Sleep { }"))
Set-Content -LiteralPath "$World\python.cmd" -Value '@if "%3"=="download" exit /b 1'
$why = try { New-Venv @{ Exe = "$World\python.cmd"; Args = @() } 6>$null } catch { $_.Exception.Message }
Test-Same "$($why -match "pip install failed") $(Test-Path "$VenvDir\mine")" "True True" -What "a download that fails leaves the old .venv"

# The Uninstall button once uninstall.ps1 is gone, on made-up shortcuts and a made-up entry.
$UninstallKey = "$World\entry"
$OutsideFolders = "$env:APPDATA\valorant-overseer", "$env:APPDATA\Valorant Overseer setup", "$OutsideParent\offline"
$command = Get-UninstallCommand
Test-Same (($command.Length - $Root.Length - $UninstallKey.Length + 160 + 75) -lt 2048) $true -What "the command is short enough for a long folder name"
$null = New-Item -ItemType Directory -Force -Path ($OutsideFolders + $UninstallKey + "$World\Links")
$shell = New-Object -ComObject WScript.Shell
foreach ($name in "$World\last\overseer.exe", "$World\gone.exe", "$World\keep.txt") {
    $link = $shell.CreateShortcut("$World\Links\Valorant Overseer $([IO.Path]::GetFileName($name)).lnk")
    $link.TargetPath = $name
    $link.Save()
}
Remove-Item -LiteralPath "$World\last\scripts\uninstall.ps1"
$body = $command -replace '^.*? -Command "' -replace '"$' -replace "\[Environment\]::GetFolderPath\('\w+'\)", "'$World\Links'"
Test-Same ($body -match "GetFolderPath") $false -What "the test never looks at the real shortcuts"
$fake = "function Read-Host { }; function sleep { }; function Get-CimInstance { if (`$env:TEST_HELPER) { [pscustomobject]@{ Name = 'pythonw.exe'; CommandLine = 'offline_launch.py' }; [pscustomobject]@{ Name = `$env:TEST_HELPER } } }; function kill { Set-Content -LiteralPath '$World\ended' -Value 'x' }; "
$fake = "Remove-Item Alias:sleep, Alias:kill -Force; $fake"
$env:TEST_HELPER = "VALORANT.exe"
$null = & powershell.exe -NoProfile -Command "$fake$body"
Test-Same "$LASTEXITCODE $(Test-Path $UninstallKey)" "1 True" -What "the command stops while Riot uses the helper"
$env:TEST_HELPER = "Valorant-Overseer-Setup (1).exe"
$null = & powershell.exe -NoProfile -Command "$fake$body"
$env:TEST_HELPER = ""
Test-Same (Test-Path "$World\ended") $true -What "the command ends a helper that only setup runs beside"
Test-Same "$(@($OutsideFolders + $UninstallKey + $OutsideParent) | Where-Object { Test-Path -LiteralPath $_ })" "$OutsideParent" -What "the command clears what Overseer left in Windows and keeps another copy"
Test-Same (Get-ChildItem -LiteralPath "$World\Links").Name "Valorant Overseer keep.txt.lnk" -What "only shortcuts that lead nowhere or to the folder go"

# Who has the port, without a look at this PC's.
$tree = [System.Management.Automation.Language.Parser]::ParseFile("$Scripts\diagnose.ps1", [ref]$null, [ref]$null)
. ([scriptblock]::Create($tree.Find({ param($node) $node.Name -eq "Get-PortOwner" }, $true).Extent.Text))
. ([scriptblock]::Create(@'
function Get-NetTCPConnection { return [pscustomobject]@{ OwningProcess = 5 } }
function Find-ProcessById { return $script:owner }
$bridge = [pscustomobject]@{ pid = 4 }
'@))
$script:owner = [pscustomobject]@{ Name = "service.exe"; CommandLine = $null }
Test-Same (Get-PortOwner 1) "foreign: service.exe (PID 5)" -What "a program whose path Windows hides has a name"
$script:owner = [pscustomobject]@{ Name = "python.exe"; CommandLine = "`"$VenvPy`" app.py" }
Test-Same (Get-PortOwner 1) "ours (Valorant Overseer, PID 5)" -What "an older backend is ours"
Write-Output "finished"
