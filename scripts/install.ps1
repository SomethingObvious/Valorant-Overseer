param([string]$Region = "")

. (Join-Path $PSScriptRoot "common.ps1")

$Regions = [ordered]@{ na = "North America"; eu = "Europe"; ap = "Asia Pacific"; kr = "Korea"; latam = "Latin America"; br = "Brazil" }

# Files that older releases shipped and this one doesn't, which would otherwise
# stay in the folder for good.
$Dropped = @(
    "b36a7b1a5d7a3b454f0e870335f41302e8c8bff3b50c0c07f709138216fde089 backend\offline_chat.pem"
    "9161a32c22ab2c89d9fd955075b68b84144d2c78f468bbc550a2cf96285d1f3e docs\assets\fonts\BarlowCondensed-Bold.woff2"
    "9eae602d10cb67d4437d0ff0cc177746701ee85351c68996fa3a36879367fe68 docs\assets\fonts\BarlowCondensed-ExtraBoldItalic.woff2"
    "c97db1d91d23b33538f7d1577927eb68612b054c622f89e57c1131ba957bf0af docs\assets\fonts\Inter.woff2"
    "186d750eb496a4c17a76385f82be6aea2ac1cf2de074a811d63786cf374ea73f docs\assets\fonts\OFL-BarlowCondensed.txt"
    "5b9321a4298cfeb6b34354164a1c3afc3db114569984c502b9b35d988fd58c57 docs\assets\fonts\OFL-Inter.txt"
    "eb29e3febf4bca393e6b5b16175bf22a0c7350009bc280c84c431fe0af51ceaa docs\assets\icon-192.png"
    "ed1027da335321f225679137b760f3417bfa5c3859e656129c76be0f4f6b502f docs\assets\shots\lineups-960.webp"
    "e803bc93cbb5c23c45a5a7d6eb331c08ac080b80116dfe4e99a105e8a492ae08 docs\assets\shots\pregame-960.webp"
    "13024a79f872b25ace96defde50d2697faf41e4dceaf24a9d9aa3cf82fc2b0b5 docs\assets\shots\pregame-960.webp"
    "71f5888782956eea43ad19fa7aa9e9400ef1737ecb07ef478bea5b1cd5a56be9 docs\assets\shots\rung-lineups-2220.webp"
    "68798dfe897c75eedbcd2a18694009be7e7e2fbeba2d6512c49b360458bec256 docs\assets\shots\rung-lineups-2220.webp"
    "88d870c295c660c867abe41e01a7a2f4fd33ef8b1e82efa0d4ca563e6ea58218 docs\assets\shots\rung-ranks-1400.webp"
    "e1456272bf7600674ee2c33ae537adc0d23e167b6cc0a1dedb42168aa441dda9 docs\assets\shots\rung-ranks-1400.webp"
    "d1629c7b998f29736beaddc74617d8f5b240e070aa0f3671d8f2410359f9d2d1 docs\assets\shots\rung-ranks-800.webp"
    "d04d58acbf476ac56f46cc472b6071d5edcf95aacda6ac7960590955be16813b docs\assets\shots\rung-ranks-800.webp"
    "571eed3b1d99fccbf2d9421b18485dfd4548c179f345f2e197e236ef145277ff docs\banner.svg"
)

# Lineup clips need yt-dlp and FFmpeg. winget checks each download against the
# hash in its own catalogue. A PC without winget, or a failed download, only
# gets a warning, as the rest of the app runs fine without them.
function Install-ClipTools {
    Step "Installing what lineup clips need"
    $winget = Get-Command winget -ErrorAction SilentlyContinue
    if (-not $winget) {
        Warn "winget isn't on this PC, so yt-dlp and FFmpeg weren't installed. Lineup clips need them."
        return
    }
    # Besides 0, winget's codes for "already installed" and "nothing newer".
    $fine = 0, -1978335189, -1978335135
    $packages = [ordered]@{ "yt-dlp" = "yt-dlp.yt-dlp"; "ffmpeg" = "Gyan.FFmpeg" }
    foreach ($tool in $packages.Keys) {
        if (Test-ClipTool $tool) { Ok "$tool is already installed."; continue }
        # Windows finds winget even when App Installer is broken, and starting
        # it then throws.
        try {
            & $winget.Source install --id $packages[$tool] --exact --silent --disable-interactivity `
                --accept-package-agreements --accept-source-agreements | Out-Null
        }
        catch {
            Warn "Couldn't start winget to install $tool ($($_.Exception.Message)). Update Clip Tools in settings tries again."
            continue
        }
        if ($LASTEXITCODE -in $fine) { Ok "$tool installed." }
        else { Warn "Couldn't install $tool (winget exit $LASTEXITCODE). Update Clip Tools in settings tries again." }
    }
}

function Read-Region {
    $codes = @($Regions.Keys)
    Step "Pick your region so the app talks to the right Riot servers:"
    for ($n = 1; $n -le $codes.Count; $n++) {
        Write-Host ("     [{0}] {1}  ({2})" -f $n, $Regions[$codes[$n - 1]], $codes[$n - 1])
    }
    $blanks = 0
    while ($true) {
        $typed = (Read-Host "  Enter a number (1-$($codes.Count))").Trim()
        if ($typed -match "^[1-$($codes.Count)]$") { return $codes[[int]$typed - 1] }
        if ($typed) {
            $blanks = 0
            Warn "Enter a number from 1 to $($codes.Count)."
            continue
        }
        if (++$blanks -ge 5) { throw "No region was picked. Run install.bat again and enter a number from 1 to $($codes.Count)." }
    }
}

Write-Host ""
Write-Host "  OVERSEER SETUP" -ForegroundColor Red
Write-Host "  Installs or repairs everything the app needs. Run it again any time." -ForegroundColor DarkGray

$lock = $null
$mutexes = @()
try {
    $lock = New-OverseerLock "install"
    $mutexes += New-OverseerMutex "Maintenance" "Another Valorant Overseer install or update is already running. Wait for it to finish, then try again."
    Stop-RunningApp
    $mutexes += New-OverseerMutex "App" "Valorant Overseer is still running and couldn't be closed automatically. Close it, then run install.bat again."
    Write-OverseerLog -Log install -Message "install/repair started (v$(Get-AppVersion))"

    Step "Checking this PC"
    $problems = @(Get-SetupProblems)
    foreach ($problem in $problems) {
        Fail $problem
        Write-OverseerLog -Log install -Level ERROR -Code VG-INSTALL-001 -Message $problem
    }
    if ($problems.Count -gt 0) { throw "This PC doesn't meet the requirements above." }
    Ok "Windows x64, writable folder, enough disk space."

    # Installing Python can close the helper too, so this comes before it.
    $faults = @(Get-VenvFaults)
    if ($faults.Count -gt 0) {
        $busy = Close-OfflineHelper
        if ($busy) { throw $busy }
    }
    $python = Initialize-Python
    # A Python put back can mend a .venv that was made from it.
    if ($faults.Count -gt 0) { $faults = @(Get-VenvFaults) }
    if ($faults.Count -eq 0) {
        Ok "The existing install is healthy, so there is nothing to reinstall."
        # Before Save-InstallMarker takes the pip out of an older installed.json.
        if (Test-OwnVenv) { Write-Text $VenvMark $VenvMade }
        Write-OverseerLog -Log install -Message "venv healthy, skipping reinstall"
    }
    else {
        foreach ($fault in $faults) {
            Note "repair needed: $fault"
            Write-OverseerLog -Log install -Level WARN -Message "repair: $fault"
        }
        New-Venv $python
        Install-Packages
    }

    $saved = Get-Region
    if ($Region) {
        if (-not $Regions.Contains($Region)) { throw "Unknown region '$Region'. Use na, eu, ap, kr, latam or br." }
        Set-Region $Region
        Ok "Region saved: $Region."
    }
    elseif ($saved) { Note "Keeping the region already set ($saved). Edit backend\.env to change it." }
    elseif (Test-CanPrompt) {
        $code = Read-Region
        Set-Region $code
        Ok "Region saved: $($Regions[$code]) ($code)."
    }
    else { throw "No region is set and there is no console to ask for one. Run install.ps1 -Region na again, or use eu, ap, kr, latam or br." }

    Install-Binaries
    if (-not (Get-AppExe) -and -not (Test-Path -LiteralPath (Join-Path $Root ".git"))) {
        throw "overseer.exe isn't in $Root. If your antivirus removed it, restore it there. Otherwise download Valorant-Overseer-Setup.exe from the releases page and run that instead."
    }
    foreach ($file in Get-ListedFiles $Dropped | Where-Object { $_.Same }) {
        Remove-Item -LiteralPath $file.Path -Force -ErrorAction SilentlyContinue
        # Refuses a folder that isn't empty.
        Get-FoldersAbove $file.Path | ForEach-Object { try { [System.IO.Directory]::Delete($_) } catch { } }
    }
    Get-SetupZips | Remove-Item -Force -ErrorAction SilentlyContinue
    New-DesktopShortcut
    Register-Uninstall
    Save-InstallMarker (Get-Region)
    # Last, since winget can hang and everything the app needs is done by now.
    # The app can't start under its own mutex or the lock. An uninstall and
    # another setup still wait for the maintenance mutex. Setup's exe can't see
    # that before it unpacks, so it looks at clip-tools.lock.
    Close-OverseerMutex $mutexes[1]
    $mutexes = @($mutexes[0])
    $installing = $lock
    $lock = New-OverseerLock "clip-tools"
    $installing.Close()
    Install-ClipTools
    Write-OverseerLog -Log install -Message "install/repair completed successfully"

    Write-Host ""
    Ok "Setup complete."
    Write-Host "  The shortcut opens the window." -ForegroundColor Green
    exit 0
}
catch {
    Write-Host ""
    Fail "Setup failed: $($_.Exception.Message)"
    Write-OverseerLog -Log install -Level ERROR -Code VG-INSTALL-001 -Message $_.Exception.Message
    Write-Host "  Fix the issue above and run install.bat again." -ForegroundColor Yellow
    Write-Host "  The details are in $(Join-Path $OverseerDir 'install.log')" -ForegroundColor DarkGray
    exit 1
}
finally {
    # The app's mutex first, then maintenance, the reverse of taking them.
    [array]::Reverse($mutexes)
    $mutexes | ForEach-Object { Close-OverseerMutex $_ }
    if ($lock) { $lock.Close() }
}
