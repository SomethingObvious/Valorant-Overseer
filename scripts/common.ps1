$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

# Started from PowerShell 7, Windows PowerShell inherits its module folders in
# place of its own two, and finds a Utility module first that it can't load.
$env:PSModulePath = "$PSHOME\Modules;$([Environment]::GetFolderPath('MyDocuments'))\WindowsPowerShell\Modules;$env:PSModulePath"
. (Join-Path $PSScriptRoot "close.ps1")

# Windows PowerShell 5.1 can still default to TLS 1.0, which python.org refuses.
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

# Left set by another program, either of these points every Python started
# from here at that program's files, and with the first none of them starts.
Remove-Item Env:PYTHONHOME, Env:PYTHONPATH -ErrorAction SilentlyContinue
# pip prints the folder it runs from, and printing a letter outside this PC's
# code page raises, which a user name in another script makes it do.
$env:PYTHONIOENCODING = "utf-8:replace"
# Save-Wheels runs pip outside a .venv, which this PC's own settings can forbid.
$env:PIP_REQUIRE_VIRTUALENV = "0"

$Root = Split-Path -Parent $PSScriptRoot
$VenvDir = Join-Path $Root ".venv"
$VenvPy = Join-Path $VenvDir "Scripts\python.exe"
$OverseerDir = Join-Path $Root ".overseer"
$EnvFile = Join-Path $Root "backend\.env"
$Requirements = Join-Path $Root "backend\requirements.txt"
$MarkerFormat = 3

function Step([string]$Text) { Write-Host "`n==> $Text" -ForegroundColor Cyan }
function Ok([string]$Text) { Write-Host "  + $Text" -ForegroundColor Green }
function Note([string]$Text) { Write-Host "  . $Text" -ForegroundColor DarkGray }
function Warn([string]$Text) { Write-Host "  ! $Text" -ForegroundColor Yellow }
function Fail([string]$Text) { Write-Host "  x $Text" -ForegroundColor Red }

function Write-Text([string]$Path, [string]$Text) {
    [System.IO.File]::WriteAllText($Path, $Text, (New-Object System.Text.UTF8Encoding($false)))
}

# Under Stop, Windows PowerShell 5.1 turns a native command's redirected stderr
# into a terminating error, so the calls that redirect it run through here.
function Invoke-Quietly([scriptblock]$Block) {
    $was = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try { & $Block } finally { $ErrorActionPreference = $was }
}

function Read-Manifest {
    $path = Join-Path $Root "runtime.json"
    if (-not [System.IO.File]::Exists($path)) {
        throw "runtime.json is missing, so this copy is incomplete. Download the release again."
    }
    return Get-Content -LiteralPath $path -Raw -Encoding UTF8 | ConvertFrom-Json
}

function Get-AppVersion {
    $path = Join-Path $Root "VERSION"
    if (-not [System.IO.File]::Exists($path)) { return "0.0.0" }
    return (Get-Content -LiteralPath $path -Raw).Trim()
}

function Get-RequirementsHash {
    if (-not (Test-Path -LiteralPath $Requirements)) { return "" }
    return (Get-FileHash -Algorithm SHA256 -LiteralPath $Requirements).Hash
}

function Test-Writable([string]$Folder) {
    try {
        $probe = [System.IO.Path]::Combine($Folder, ".overseer-write-test-" + [Guid]::NewGuid().ToString("N"))
        [System.IO.File]::WriteAllText($probe, "x")
        Remove-Item -LiteralPath $probe -Force
        return $true
    }
    catch { return $false }
}

$Script:Redactions = @(
    '([?&](?:s|t|token|key)=)[^&\s"'']+', '$1[REDACTED]'
    '\b([st]=)[A-Za-z0-9._~-]{8,}', '$1[REDACTED]'
    '("(?:token|password|apiKey|api_key|key|secret|authorization)"\s*:\s*")[^"]+(")', '$1[REDACTED]$2'
    '\b(Basic|Bearer)\s+[A-Za-z0-9+/=_\-.]{8,}', '$1 [REDACTED]'
    '\b(password|token|secret|api_key|apikey|authorization)\s*[=:]\s*\S+', '$1=[REDACTED]'
    '\b[A-Za-z0-9_\-]{6,}\.[A-Za-z0-9_\-]{6,}:[A-Za-z0-9_\-]{16,}\b', '[REDACTED-KEY]'
    '\b([0-9a-fA-F]{8})[0-9a-fA-F\-]{24,}\b', '$1...[REDACTED]'
    '\b(\d{6})\d{11,}\b', '$1...[REDACTED]'
)
if ($env:USERPROFILE) {
    $Script:Redactions += ([regex]::Escape($env:USERPROFILE) -replace '\\\\', '[\\/]+'), '%USERPROFILE%'
}

function Protect-OverseerText([string]$Text) {
    for ($i = 0; $i -lt $Script:Redactions.Count; $i += 2) {
        $Text = [regex]::Replace($Text, $Script:Redactions[$i], $Script:Redactions[$i + 1], "IgnoreCase")
    }
    return $Text
}

function Write-OverseerLog {
    param([string]$Log, [string]$Level = "INFO", [string]$Code = "", [string]$Message)
    try {
        $null = New-Item -ItemType Directory -Force -Path $OverseerDir
        $file = Join-Path $OverseerDir "$Log.log"
        if ((Test-Path $file) -and (Get-Item $file).Length -gt 2MB) {
            foreach ($n in 4..1) {
                if (Test-Path "$file.$n") { Move-Item -Force "$file.$n" "$file.$($n + 1)" }
            }
            Move-Item -Force $file "$file.1"
        }
        $stamp = [DateTime]::UtcNow.ToString("yyyy-MM-ddTHH:mm:ss.fffZ")
        $words = @($stamp, "[$Log]", $Level, $Code, (Protect-OverseerText $Message)) | Where-Object { $_ }
        [System.IO.File]::AppendAllText($file, ($words -join " ") + "`r`n", (New-Object System.Text.UTF8Encoding($false)))
    }
    catch { }
}

function Show-FatalDialog([string]$Message, [string]$LogName) {
    $text = "$Message`n`nDetails: $(Join-Path $OverseerDir "$LogName.log")"
    try {
        Add-Type -AssemblyName System.Windows.Forms
        $null = [System.Windows.Forms.MessageBox]::Show($text, "Valorant Overseer", "OK", "Error")
    }
    catch { Fail $text }
}

function New-OverseerLock([string]$Name) {
    $null = New-Item -ItemType Directory -Force -Path $OverseerDir
    try { return [System.IO.File]::Open((Join-Path $OverseerDir "$Name.lock"), "OpenOrCreate", "ReadWrite", "None") }
    catch { throw "Another Valorant Overseer $Name operation is already running. Wait for it to finish and try again." }
}

# Whether it is a full path to a folder that exists. What subst prints for a
# letter outside this PC's code page isn't, and neither is a volume's name.
function Test-FullFolder([string]$Path) {
    return $Path -match '^([a-zA-Z]:\\|\\\\[^\\?]+\\[^\\]+)' -and [System.IO.Directory]::Exists($Path)
}

# Where subst, net use, a junction, or a link leads first on the way to the
# folder, or nothing when none does or it can't be made out.
function Get-NextPath([string]$Full) {
    $to = $null
    if ($Full -match '^[a-zA-Z]:') {
        $drive = $Full.Substring(0, 2)
        $to = (Get-PSDrive -Name $drive[0] -PSProvider FileSystem -ErrorAction SilentlyContinue).DisplayRoot
        foreach ($line in & "$env:SystemRoot\System32\subst.exe") {
            if ($line -match '^(\w:)\\: => (.+)$' -and $Matches[1] -eq $drive) { $to = $Matches[2] }
        }
        $rest = $Full.Substring(2)
    }
    $at = [System.IO.Path]::GetPathRoot($Full)
    foreach ($part in $Full.Substring($at.Length).Split('\') | Where-Object { $_ }) {
        if ($to) { break }
        $parent = $at
        $at = [System.IO.Path]::Combine($at, $part)
        $item = Get-Item -LiteralPath $at -Force -ErrorAction SilentlyContinue
        if ($item.LinkType -notin "Junction", "SymbolicLink") { continue }
        $to = [string]@($item.Target)[0]
        $rest = $Full.Substring($at.Length)
        # A link can be stored without its drive, or from the folder it is in.
        if ($to -match '^\\(?!\\)') { $to = [System.IO.Path]::GetPathRoot($parent).TrimEnd('\') + $to }
        elseif ($to -notmatch '^([a-zA-Z]:|\\\\|UNC\\)') { $to = $parent.TrimEnd('\') + '\' + $to }
    }
    if (-not $to) { return $null }
    $next = ($to -replace '^\\\\\?\\', '' -replace '^UNC\\', '\\').TrimEnd('\') + '\' + $rest.TrimStart('\')
    if (-not (Test-FullFolder $next)) { return $null }
    $next = [System.IO.Path]::GetFullPath($next)
    if ($next.Length -gt 3) { $next = $next.TrimEnd('\') }
    return $next
}

# The folder with subst and mapped drives, junctions, and links followed, as
# Python's Path.resolve() does.
function Get-RealPath([string]$Path) {
    $full = [System.IO.Path]::GetFullPath($Path)
    foreach ($hop in 1..20) {
        $next = Get-NextPath $full
        if (-not $next -or $next -eq $full) { break }
        $full = $next
    }
    return $full
}
$RealRoot = Get-RealPath $Root
# The window may have been opened by either name.
$Roots = @($Root, $RealRoot | Select-Object -Unique)

function Test-SameFolder([string]$One, [string]$Other) {
    return $One -eq $Other -or (Get-RealPath $One) -eq (Get-RealPath $Other)
}

# Deletes a folder with nothing in it. For a link, that is the folder it leads
# to and then the link, because Windows deletes a link whatever is behind it.
function Remove-EmptyFolder([string]$Path) {
    # Another program can hold the folder for a moment.
    $until = [DateTime]::UtcNow.AddSeconds(2)
    while ([System.IO.Directory]::Exists($Path)) {
        try {
            if ([System.IO.Directory]::GetFileSystemEntries($Path).Count -gt 0) { return }
            [System.IO.Directory]::Delete((Get-RealPath $Path))
            [System.IO.Directory]::Delete($Path)
        }
        catch {
            if ([DateTime]::UtcNow -gt $until) { return }
            if ([System.IO.Directory]::Exists($Path)) { Start-Sleep -Milliseconds 200 }
        }
    }
}

# Names this install folder in the mutexes and the install marker, and has to
# come out the same as _path_fingerprint in backend\run.py. That is why only A
# to Z is lowered, on both sides.
function Get-FolderId {
    $path = $RealRoot.TrimEnd('\')
    $lowered = [regex]::Replace($path, '[A-Z]', { param($m) $m.Value.ToLowerInvariant() })
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try { $digest = $sha.ComputeHash([System.Text.Encoding]::UTF8.GetBytes($lowered)) }
    finally { $sha.Dispose() }
    return -join ($digest[0..7] | ForEach-Object { $_.ToString("X2") })
}

function New-OverseerMutex([string]$Purpose, [string]$Busy) {
    $mutex = New-Object System.Threading.Mutex($false, "Local\Overseer-$Purpose-$(Get-FolderId)")
    try { $mine = $mutex.WaitOne(0) }
    catch [System.Threading.AbandonedMutexException] { $mine = $true }
    if ($mine) { return $mutex }
    $mutex.Dispose()
    throw $Busy
}

function Close-OverseerMutex($Mutex) {
    if (-not $Mutex) { return }
    try { $Mutex.ReleaseMutex() } catch { }
    $Mutex.Dispose()
}

function Test-Alive([int]$Id) {
    return [bool](Get-CimInstance Win32_Process -Filter "ProcessId=$Id" -ErrorAction SilentlyContinue)
}

function Wait-Exit([int]$Id, [int]$Seconds) {
    $until = [DateTime]::UtcNow.AddSeconds($Seconds)
    while ((Test-Alive $Id) -and [DateTime]::UtcNow -lt $until) { Start-Sleep -Milliseconds 200 }
    return -not (Test-Alive $Id)
}

# The backend that runtime-state.json names, with its port, while it runs. A
# process that started after that was written has only been given the same PID.
function Get-RunningApp {
    try {
        $state = Get-Content -LiteralPath (Join-Path $OverseerDir "runtime-state.json") -Raw -Encoding UTF8 | ConvertFrom-Json
        $process = Get-CimInstance Win32_Process -Filter "ProcessId=$([int]$state.pid)"
        $written = [DateTimeOffset]::FromUnixTimeSeconds([long]$state.startedAt + 1).UtcDateTime
        if ($process.Name -like "python*" -and $process.CreationDate.ToUniversalTime() -le $written) { return $state }
    }
    catch { }
    return $null
}

function Close-OverseerWindow {
    if (Close-OverseerApp -Folders $Roots -Names "overseer") {
        throw "Overseer is still open. Save or close what you're working on, close Overseer, then try again."
    }
}

# The first of these files that Windows won't let anybody write to, so
# something is running it. It finds one run as administrator too, whose path
# Windows hides. An antivirus scan also holds a file, but not for long.
function Get-OpenExe([string[]]$Names) {
    foreach ($name in $Names) {
        $path = Join-Path $Root $name
        $until = [DateTime]::UtcNow.AddSeconds(3)
        while ([System.IO.File]::Exists($path)) {
            try { [System.IO.File]::Open($path, "Open", "Write", "ReadWrite").Dispose(); break }
            catch [System.UnauthorizedAccessException] { break }
            catch [System.IO.IOException] {
                if ([DateTime]::UtcNow -gt $until) { return $path }
                Start-Sleep -Milliseconds 200
            }
        }
    }
    return $null
}

function Stop-RunningApp {
    Close-OverseerWindow
    $app = Get-RunningApp
    if (-not $app) { return }
    Note "Closing the running Valorant Overseer (PID $($app.pid)) first."
    Write-OverseerLog -Log install -Message "closing running app pid=$($app.pid) before maintenance"
    Invoke-Quietly { & taskkill /PID $app.pid /T 2>&1 | Out-Null }
    if (-not (Wait-Exit $app.pid 3)) { Invoke-Quietly { & taskkill /PID $app.pid /T /F 2>&1 | Out-Null } }
    $null = Wait-Exit $app.pid 5
    Ok "Closed the running app."
}

function Get-SetupProblems {
    $os = [Environment]::OSVersion.Version
    if ($os.Major -lt 10) { "Windows 10 or 11 is required (this is Windows $($os.Major).$($os.Minor))." }
    if (-not [Environment]::Is64BitOperatingSystem) { "64-bit Windows is required." }
    $arch = $env:PROCESSOR_ARCHITECTURE
    if ($env:PROCESSOR_ARCHITEW6432) { $arch = $env:PROCESSOR_ARCHITEW6432 }
    if ($arch -ne "AMD64") { "This release runs on x64 PCs only, and this one is $arch. ARM64 isn't supported yet." }
    if ($Root -match '\.zip[\\/]|\\Temp1_[^\\]*\\') {
        "This is running from inside the ZIP file. Extract it first (right-click it and pick Extract All), then run install.bat from the extracted folder."
    }
    # PowerShell reads [ ] in a -Path argument as a wildcard, and these scripts
    # hand the install folder to -Path all over the place.
    if ($Root -match '[\[\]]') {
        "The folder name has square brackets in it: '$Root'. Rename it without them, say 'overseer [1]' to 'overseer', then run install.bat again."
    }
    foreach ($folder in $Root, [System.IO.Path]::GetTempPath()) {
        if (-not (Test-Writable $folder)) {
            "The folder '$folder' isn't writable. Move Valorant Overseer to a folder you can write to, like Documents."
        }
    }
    try {
        $drive = (Get-Item -LiteralPath $RealRoot).PSDrive
        if ($null -ne $drive.Free -and $drive.Free -lt 2GB) { "Drive $($drive.Name): has less than 2 GB free. Free some space and try again." }
    }
    catch { }
}

function Test-CanPrompt {
    try { return -not [Console]::IsInputRedirected } catch { return $false }
}

function Get-PythonInfo([string]$Exe, [string[]]$Prefix = @()) {
    try {
        $said = Invoke-Quietly { & $Exe @($Prefix + (Join-Path $PSScriptRoot "python_probe.py")) 2>$null }
        if ($LASTEXITCODE -ne 0 -or -not $said) { return $null }
        return @($said)[-1] | ConvertFrom-Json
    }
    catch { return $null }
}

function Test-RightPython($Info, $Manifest) {
    # The Microsoft Store's Python keeps a copy of AppData to itself, so what
    # it writes into an install there is never seen by the window.
    return [bool]$Info -and "$($Info.base)" -notmatch '\\WindowsApps\\' -and
    $Info.kind -eq "CPython" -and $Info.version -eq $Manifest.python.version -and
    $Info.bits -eq 64 -and $Info.machine -eq "AMD64"
}

function Get-PythonChoices($Manifest) {
    $short = ($Manifest.python.version -split '\.')[0..1] -join '.'
    foreach ($name in "py", "python", "python3") {
        if (-not (Get-Command $name -ErrorAction SilentlyContinue)) { continue }
        $prefix = @()
        if ($name -eq "py") { $prefix = @("-$short") }
        @{ Exe = $name; Args = $prefix }
    }
    $keys = "HKCU:\Software\Python\PythonCore", "HKLM:\Software\Python\PythonCore", "HKLM:\Software\WOW6432Node\Python\PythonCore"
    $folders = @($keys | ForEach-Object { (Get-ItemProperty -Path "$_\$short\InstallPath" -ErrorAction SilentlyContinue).'(default)' })
    $folders += Join-Path $env:LOCALAPPDATA "Programs\Python\Python$($short -replace '\.', '')"
    foreach ($folder in ($folders | Where-Object { $_ })) {
        $exe = [System.IO.Path]::Combine($folder, "python.exe")
        if (Test-Path $exe) { @{ Exe = $exe; Args = @() } }
    }
}

function Find-Python {
    $manifest = Read-Manifest
    foreach ($choice in (Get-PythonChoices $manifest)) {
        $info = Get-PythonInfo $choice.Exe $choice.Args
        $what = "$($choice.Exe) $($choice.Args -join ' ')".Trim()
        if (Test-RightPython $info $manifest) {
            Write-OverseerLog -Log install -Message "accepted python: $what is $($info.version) $($info.machine) $($info.bits)-bit at $($info.exe)"
            return $choice
        }
        $why = "does not run (Store alias or broken launcher)"
        if ($info) { $why = "$($info.kind) $($info.version) $($info.machine) $($info.bits)-bit" }
        Write-OverseerLog -Log install -Level WARN -Message "rejected python candidate ${what}: $why"
    }
    return $null
}

function Install-Python($Manifest) {
    $pin = $Manifest.python
    Step "Installing Python $($pin.version) (64-bit, from python.org)"
    # Off PATH and without the py launcher, so a Python already here still
    # answers to python and py. Find-Python finds this one by its folder.
    $setup = Join-Path $env:TEMP "overseer-python-$([Guid]::NewGuid().ToString('N')).exe"
    try {
        Note "Downloading $($pin.download)"
        Invoke-WebRequest -Uri $pin.download -OutFile $setup -TimeoutSec 600
        $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $setup).Hash
        if ($hash -ne $pin.sha256) { throw "The Python installer's SHA-256 is $hash, not the pinned $($pin.sha256), so it won't be run." }
        $signature = Get-AuthenticodeSignature -LiteralPath $setup
        if ($signature.Status -ne "Valid" -or $signature.SignerCertificate.Subject -ne $pin.signer) {
            throw "The Python installer's signature didn't check out (status $($signature.Status)), so it won't be run."
        }
        Ok "Installer verified by SHA-256 and Authenticode."
        $run = Start-Process -FilePath $setup -Wait -PassThru -ArgumentList "/quiet /norestart InstallAllUsers=0 PrependPath=0 Include_pip=1 Include_launcher=0"
        if ($run.ExitCode -eq 1638) {
            throw "A newer Python $(($pin.version -split '\.')[0..1] -join '.') is on this PC, and it can't sit beside the $($pin.version) that Overseer needs. Remove it in Settings > Apps, then run install.bat again."
        }
        # 3010 means it is installed and Windows wants a restart at some point.
        if ($run.ExitCode -notin 0, 3010) { throw "The Python installer failed with exit code $($run.ExitCode)." }
    }
    finally { Remove-Item -LiteralPath $setup -Force -ErrorAction SilentlyContinue }
}

function Initialize-Python {
    $manifest = Read-Manifest
    $python = Find-Python
    if (-not $python) {
        Note "No CPython $($manifest.python.version) x64 found on this PC."
        Install-Python $manifest
        $python = Find-Python
    }
    if (-not $python) {
        throw "VG-PY-001 Couldn't find or install CPython $($manifest.python.version) 64-bit. Install it yourself from $($manifest.python.download), then run install.bat again."
    }
    Ok "Python $($manifest.python.version) x64 ready."
    return $python
}

function Get-PipVersion {
    $said = Invoke-Quietly { & $VenvPy -m pip --version 2>$null }
    if ($LASTEXITCODE -eq 0 -and "$said" -match 'pip\s+(\S+)') { return $Matches[1] }
    return $null
}

function Read-InstallMarker {
    try { return Get-Content (Join-Path $OverseerDir "installed.json") -Raw -Encoding UTF8 | ConvertFrom-Json }
    catch { return $null }
}

# What is wrong with the venv, or nothing when it is fine. -Quick is the
# launcher's check, which never starts Python.
function Get-VenvFaults([switch]$Quick) {
    if (-not (Test-Path $VenvPy)) { return "no python.exe in .venv" }
    $manifest = Read-Manifest
    $venvAt = [System.IO.Path]::GetFullPath($VenvDir).TrimEnd('\')
    $faults = @()
    $cfgFile = Join-Path $VenvDir "pyvenv.cfg"
    if (-not (Test-Path $cfgFile)) { $faults += "venv has no pyvenv.cfg (incomplete or corrupt environment)" }
    else {
        try {
            $cfg = Get-Content $cfgFile -Raw -Encoding UTF8
            # pyvenv.cfg keeps the command that made the venv, folder and all,
            # which catches one copied in from somewhere else.
            if ($cfg -match '(?im)^command\s*=.*-m venv\s+(.+)$') {
                $madeFor = $Matches[1].Trim().Trim([char[]]@('"', "'"))
                if (-not [System.IO.Path]::IsPathRooted($madeFor)) { $madeFor = Join-Path $Root $madeFor }
                $madeFor = [System.IO.Path]::GetFullPath($madeFor).TrimEnd('\')
                if (-not (Test-SameFolder $madeFor $venvAt)) { $faults += "venv was created for another folder ('$madeFor' vs '$venvAt')" }
            }
            # Updating or removing Python takes the venv's base interpreter
            # with it, and the venv's own python.exe then exits at once.
            if ($cfg -match '(?im)^home\s*=\s*(.+)$') {
                $base = $Matches[1].Trim()
                if (-not (Test-Path ([System.IO.Path]::Combine($base, "python.exe")))) { $faults += "the Python the venv was made from is gone ($base)" }
            }
        }
        catch { $faults += "pyvenv.cfg is unreadable" }
    }
    $marker = Read-InstallMarker
    if ($marker.folder -and $marker.folder -ne (Get-FolderId)) { $faults += "installation folder moved since the venv was created" }
    $recorded = $null
    try { $recorded = (Get-Content (Join-Path $OverseerDir "deps.json") -Raw | ConvertFrom-Json).requirements } catch { }
    $stale = "requirements.txt changed since packages were installed (hash mismatch)"
    $depsStale = -not $recorded -or $recorded -ne (Get-RequirementsHash)
    if ($Quick) {
        if ($depsStale) { $faults += $stale }
        return $faults
    }

    $info = Get-PythonInfo $VenvPy
    if (-not $info) { return $faults + "venv python does not run (moved or corrupt venv)" }
    if (-not (Test-RightPython $info $manifest)) {
        $faults += "venv python is $($info.kind) $($info.version) $($info.machine) $($info.bits)-bit, need CPython $($manifest.python.version) x64"
    }
    if ($info.home -eq $info.base) { $faults += "python in .venv is not a virtual environment" }
    $prefix = ""
    if ($info.home) { $prefix = [System.IO.Path]::GetFullPath($info.home).TrimEnd('\') }
    if (-not $prefix -or -not (Test-SameFolder $prefix $venvAt)) { $faults += "venv prefix is '$prefix', not '$venvAt', so the venv was moved" }
    if ($info.base -and -not (Test-Path ([System.IO.Path]::Combine($info.base, "python.exe")))) { $faults += "venv base interpreter is gone ($($info.base))" }
    if ($faults) { return $faults }

    if ($depsStale) { $faults += $stale }
    $checks = [ordered]@{
        "pip check reports broken or missing dependencies"                 = @("-m", "pip", "check")
        "installed package versions do not exactly match requirements.txt" = @((Join-Path $PSScriptRoot "verify_installed.py"), "--requirements", $Requirements)
        "required packages fail to import"                                 = @((Join-Path $PSScriptRoot "import_smoke.py"))
    }
    foreach ($fault in $checks.Keys) {
        Invoke-Quietly { & $VenvPy @($checks[$fault]) 2>&1 | Out-Null }
        if ($LASTEXITCODE -ne 0) { $faults += $fault }
    }
    return $faults
}

# New-Venv puts this in the .venv before anything else, since the folder that
# the app is unpacked into can have a .venv of the player's own.
$VenvMark = Join-Path $VenvDir "made-by-overseer.txt"
$VenvMade = "Overseer made this .venv, and deletes it when it is repaired or uninstalled."
# Without a mark, it is still Overseer's in setup's own folder, or beside an
# installed.json that names a pip, which only the releases without marks wrote.
function Test-OwnVenv {
    return (Test-Path -LiteralPath $VenvMark) -or $Roots -contains "$env:LOCALAPPDATA\Programs\Valorant Overseer" -or [bool](Read-InstallMarker).pip
}

# Fetched while the old .venv is still there, so that one that works outlives a
# download that fails. A Python without pip leaves it all to Install-Packages.
$WheelDir = Join-Path $OverseerDir "wheels"
function Save-Wheels($Python) {
    Invoke-Quietly { & $Python.Exe @($Python.Args + @("-m", "pip", "--version")) 2>&1 | Out-Null }
    if ($LASTEXITCODE -ne 0) { return }
    Invoke-Pip $Python.Exe ($Python.Args + @("-m", "pip", "download", "--only-binary", ":all:", "--dest", $WheelDir))
}

function Invoke-Pip([string]$Exe, [string[]]$Arguments) {
    foreach ($round in 1..3) {
        & $Exe @Arguments --require-hashes -r $Requirements
        if ($LASTEXITCODE -eq 0) { return }
        if ($round -eq 3) { throw "VG-DEPS-001 pip install failed. Check your internet connection, then run install.bat again." }
        Warn "pip install failed. Trying again ($($round + 1) of 3)."
        Start-Sleep -Seconds 3
    }
}

function New-Venv($Python) {
    Remove-Item -Recurse -Force -LiteralPath $WheelDir -ErrorAction SilentlyContinue
    if (-not (Test-Path -LiteralPath $VenvDir)) { Step "Creating the Python environment (.venv)" }
    else {
        Step "Rebuilding the Python environment (.venv)"
        if (-not (Test-OwnVenv)) { throw "Overseer didn't make $VenvDir, so it won't replace it. Rename or delete that folder if you don't need it, or move Overseer to a folder of its own. Then run install.bat again." }
        $held = Get-OpenExe ".venv\Scripts\python.exe", ".venv\Scripts\pythonw.exe"
        if ($held) { throw "$held is still running. Close Overseer, then run install.bat again. If that doesn't help, restart your PC first." }
        Save-Wheels $Python
        try { Remove-Item -Recurse -Force -LiteralPath $VenvDir }
        catch {
            # The mark may be gone already, and the next try needs it.
            if (Test-Path -LiteralPath $VenvDir) { Write-Text $VenvMark $VenvMade }
            throw "Couldn't remove the old .venv ($($_.Exception.Message)). Close any running Valorant Overseer windows (and any antivirus quarantine on that folder), then run install.bat again."
        }
    }
    $null = New-Item -ItemType Directory -Force -Path $VenvDir
    Write-Text $VenvMark $VenvMade
    & $Python.Exe @($Python.Args + @("-m", "venv", $VenvDir))
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $VenvPy)) { throw "Couldn't create .venv (exit code $LASTEXITCODE)." }
}

function Install-Packages {
    Step "Installing the pinned Python packages"
    $from = if (Test-Path -LiteralPath $WheelDir) { @("--no-index", "--find-links", $WheelDir) } else { @() }
    Invoke-Pip $VenvPy (@("-m", "pip", "install") + $from)
    Remove-Item -Recurse -Force -LiteralPath $WheelDir -ErrorAction SilentlyContinue
    $checks = [ordered]@{
        "pip check failed after the install, so the packages don't agree with each other" = @("-m", "pip", "check")
        "installed package versions do not exactly match requirements.txt"                = @((Join-Path $PSScriptRoot "verify_installed.py"), "--requirements", $Requirements)
        "import smoke test failed after install"                                          = @((Join-Path $PSScriptRoot "import_smoke.py"))
    }
    foreach ($fault in $checks.Keys) {
        & $VenvPy @($checks[$fault])
        if ($LASTEXITCODE -ne 0) { throw "VG-DEPS-001 $fault." }
    }
    Ok "Python packages installed and verified."
}

function Save-InstallMarker([string]$Region) {
    $manifest = Read-Manifest
    $hash = Get-RequirementsHash
    $null = New-Item -ItemType Directory -Force -Path $OverseerDir
    $marker = [ordered]@{
        format       = $MarkerFormat
        version      = (Get-AppVersion)
        region       = $Region
        python       = $manifest.python.version
        requirements = $hash
        folder       = (Get-FolderId)
        at           = [DateTime]::UtcNow.ToString("o")
    }
    Write-Text (Join-Path $OverseerDir "installed.json") ($marker | ConvertTo-Json)
    Write-Text (Join-Path $OverseerDir "deps.json") (@{ requirements = $hash } | ConvertTo-Json)
}

function Get-MarkerFault {
    if (-not (Test-Path (Join-Path $OverseerDir "installed.json"))) { return "not installed (no marker)" }
    $marker = Read-InstallMarker
    $version = Get-AppVersion
    if (-not $marker) { return "install marker is corrupt" }
    if ([int]$marker.format -ne $MarkerFormat) { return "install marker is from an older setup" }
    if ($marker.version -ne $version) { return "install marker version '$($marker.version)' does not match app version '$version'" }
    if ($marker.requirements -ne (Get-RequirementsHash)) { return "app files changed since install (requirements hash mismatch)" }
    if ($marker.folder -ne (Get-FolderId)) { return "the folder was moved since install" }
    return $null
}

function Get-Region {
    if (-not (Test-Path $EnvFile)) { return $null }
    $line = Select-String -LiteralPath $EnvFile -Pattern '^\s*RIOT_REGION\s*=\s*(.+)$' -Encoding UTF8 | Select-Object -First 1
    if (-not $line) { return $null }
    return $line.Matches[0].Groups[1].Value.Trim()
}

function Set-Region([string]$Region) {
    $kept = @()
    if (Test-Path $EnvFile) { $kept = @(Get-Content $EnvFile -Encoding UTF8 | Where-Object { $_ -notmatch '^\s*RIOT_REGION\s*=' }) }
    Write-Text $EnvFile ((($kept + "RIOT_REGION=$Region") -join "`r`n") + "`r`n")
}

# Whether yt-dlp or ffmpeg is here, in the same places the backend looks. Those
# are winget's links, then its package folders, which a process started before
# they were added doesn't have on PATH, and then PATH itself.
function Test-ClipTool([string]$Tool) {
    $store = Join-Path $env:LOCALAPPDATA "Microsoft\WinGet"
    return (Test-Path (Join-Path $store "Links\$Tool.exe")) -or
    [bool](Get-ChildItem (Join-Path $store "Packages") -Recurse -Depth 3 -Filter "$Tool.exe" -ErrorAction SilentlyContinue | Select-Object -First 1) -or
    [bool](Get-Command "$Tool.exe" -CommandType Application -ErrorAction SilentlyContinue)
}

function Get-AppExe {
    return @((Join-Path $Root "overseer.exe"), (Join-Path $Root "crates\target\release\overseer.exe")) |
        Where-Object { Test-Path $_ } | Select-Object -First 1
}

$Script:ReleaseForbidden = @(
    '(^|/)\.env$', '\.env\.local', '(^|/)frontend/', '(^|/)node_modules/', '(^|/)__pycache__/', '\.pyc$',
    '(^|/)\.venv/', '(^|/)\.overseer/', '(^|/)backend/data/', '(^|/)\.next/', '(^|/)\.git/', '(^|/)ops/',
    '(^|/)vendor/', '(^|/)tests/', '(^|/)\.github/', '(^|/)\.[^/]+/', 'client_id$'
)

# Windows PowerShell reads a .ps1 without a BOM in the old code page, and cmd
# trips over a BOM and loses its place in a .bat with bare LF endings.
function Get-EncodingFault([System.IO.FileInfo]$File) {
    $bytes = [System.IO.File]::ReadAllBytes($File.FullName)
    $bom = $bytes.Length -ge 3 -and $bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF
    if ($File.Extension -eq ".ps1" -and -not $bom) { return "$($File.Name) isn't UTF-8 with a BOM." }
    if ($File.Extension -eq ".bat" -and $bom) { return "$($File.Name) has a byte-order mark." }
    if ([System.Text.Encoding]::UTF8.GetString($bytes).Replace("`r`n", "").Contains("`n")) { return "$($File.Name) has LF-only line endings." }
    return $null
}

# The app's zip, which setup leaves behind when it is ended while it unpacks.
function Get-SetupZips {
    return @(Get-ChildItem -LiteralPath $Root -Filter "overseer-setup-*.zip" -File -Force |
            Where-Object { $_.Name -match '^overseer-setup-(\d+|unpacking)\.zip$' } | ForEach-Object FullName)
}

# The folders between $Root and the path, the deepest first.
function Get-FoldersAbove([string]$Path) {
    $dir = [System.IO.Path]::GetDirectoryName($Path)
    while ($dir -and $dir.StartsWith($Root.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase) -and $dir.Length -gt $Root.Length) {
        $dir
        $dir = [System.IO.Path]::GetDirectoryName($dir)
    }
}

# Whether a junction or a link is on the way from $Root, so that the path is
# really in some other folder.
function Test-Linked([string]$Path) {
    return @(Get-FoldersAbove $Path | Where-Object {
            (Get-Item -LiteralPath $_ -Force -ErrorAction SilentlyContinue).LinkType -in "Junction", "SymbolicLink"
        }).Count -gt 0
}

# The files that lines of "SHA-256 path" name, with Same for whether each is
# still the one that shipped, and $null for one that can't be read. The folder
# can hold somebody's own files, under the same names even, so a line that
# isn't a plain file in $Root is left out.
function Get-ListedFiles([string[]]$Lines) {
    foreach ($line in $Lines) {
        if ($line -notmatch '^([0-9A-Fa-f]{64}) (.+)$') { continue }
        $hash = $Matches[1]
        try { $file = [System.IO.Path]::GetFullPath((Join-Path $Root $Matches[2].Trim())) } catch { continue }
        if (-not $file.StartsWith($Root.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)) { continue }
        if (-not [System.IO.File]::Exists($file) -or (Test-Linked $file)) { continue }
        $same = try { (Get-FileHash -LiteralPath $file -Algorithm SHA256 -ErrorAction Stop).Hash -eq $hash } catch { $null }
        [pscustomobject]@{ Path = $file; Same = $same }
    }
}

# The uninstaller deletes what shipped.txt lists, so it has to list the release's files and nothing else.
function Get-ShippedFault([string]$Tree) {
    $listed = @{}
    foreach ($line in Get-Content -LiteralPath (Join-Path $Tree "scripts\shipped.txt") -Encoding UTF8) {
        if ($line -notmatch '^([0-9A-F]{64}) (.+)$') { return "scripts\shipped.txt has a line without a hash and a path: $line" }
        $listed[$Matches[2]] = $Matches[1]
    }
    $outside = @($listed.Keys | Where-Object { $_ -match '(^|[\\/])\.\.?([\\/]|$)|^[\\/]|:' })
    if ($outside.Count -gt 0) { return "scripts\shipped.txt names a path outside the release: $($outside[0])" }
    $there = @(Get-ChildItem -LiteralPath $Tree -Recurse -File -Force | ForEach-Object { $_.FullName.Substring($Tree.Length + 1) } |
            Where-Object { $_ -ne "scripts\shipped.txt" })
    $extra = @($listed.Keys | Where-Object { $there -cnotcontains $_ })
    if ($extra.Count -gt 0) { return "scripts\shipped.txt names a file the release doesn't have: $($extra[0])" }
    $unlisted = @($there | Where-Object { $listed.Keys -cnotcontains $_ })
    if ($unlisted.Count -gt 0) { return "scripts\shipped.txt leaves out a file in the release: $($unlisted[0])" }
    $wrong = @($there | Where-Object { (Get-FileHash -LiteralPath (Join-Path $Tree $_) -Algorithm SHA256).Hash -ne $listed[$_] })
    if ($wrong.Count -gt 0) { return "scripts\shipped.txt has the wrong hash for $($wrong[0])" }
    return $null
}

# Without the static runtime an exe needs vcruntime140.dll, which a clean Windows doesn't have.
function Get-BinaryFault([string]$Path, [string]$Version) {
    $name = Split-Path -Leaf $Path
    $built = (Get-Item -LiteralPath $Path).VersionInfo.ProductVersion
    if ($built -ne $Version) { return "$name is version '$built', not '$Version'. Set the version in crates\Cargo.toml, then run cargo build --release in crates." }
    $text = [System.IO.File]::ReadAllText($Path, [System.Text.Encoding]::GetEncoding(28591))
    if ($text -match '(?i)(vcruntime|msvcp)\d[\w]*\.dll') {
        return "$name needs $($Matches[0]). Add -Ctarget-feature=+crt-static to the rustflags in crates\.cargo\config.toml and run cargo build --release again."
    }
    return $null
}

# The first address in the text. Riot's chat IDs and names such as icon@2x.png only look like one.
function Find-Address([string]$Text) {
    foreach ($m in [regex]::Matches($Text, '[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}')) {
        if ($m.Value -notmatch '@(users\.noreply\.github\.com|([a-z0-9-]+\.)*pvp\.net|\dx\.(png|jpe?g|svg|ico|webp|gif))$') { return $m.Value }
    }
    return $null
}

function Get-Cargo {
    $onPath = Get-Command cargo -ErrorAction SilentlyContinue
    if ($onPath) { return $onPath.Source }
    # $home is read-only.
    $installed = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
    if (Test-Path $installed) { return $installed }
    return $null
}

function Install-Binaries {
    # A source tree builds the window and the wizard into crates\target\release. An
    # install runs them from beside the launcher, where a pin and a shortcut can
    # find them and a rebuild never has to fight the running app for the file. They
    # are copied when the build is newer, so running setup again picks up a new
    # build.
    foreach ($name in @("overseer.exe", "overseer-setup.exe")) {
        $built = Join-Path $Root "crates\target\release\$name"
        $placed = Join-Path $Root $name
        if (-not (Test-Path $built)) { continue }
        if ((Test-Path $placed) -and ((Get-Item $placed).LastWriteTimeUtc -ge (Get-Item $built).LastWriteTimeUtc)) { continue }
        try {
            if ($name -eq "overseer.exe") { Close-OverseerWindow }
            Copy-Item -Force -LiteralPath $built -Destination $placed
            Ok "Copied $name from the latest build."
        }
        catch { Warn "Couldn't place $name ($($_.Exception.Message))." }
    }
}

function Update-ShortcutIcon {
    # Windows caches a shortcut's icon by path, so a new logo at the same path
    # keeps showing the old one on the taskbar. A copy named for its contents
    # moves whenever the logo changes. The old copies stay, because a taskbar
    # pin goes on pointing at the one it was made with.
    $ico = Join-Path $Root "assets\overseer.ico"
    if (-not (Test-Path -LiteralPath $ico)) { return $null }
    $hash = (Get-FileHash -LiteralPath $ico -Algorithm SHA256).Hash.Substring(0, 12).ToLowerInvariant()
    $dir = Join-Path $Root ".overseer"
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $copy = Join-Path $dir "icon-$hash.ico"
    if (-not (Test-Path -LiteralPath $copy)) {
        Copy-Item -LiteralPath $ico -Destination $copy
    }
    return $copy
}

function Set-OverseerShortcut([string]$Lnk, [string]$Target, [string]$Arguments, [string]$Description) {
    # The shell's own link object, which starts from an empty file.
    # WScript.Shell's refuses a path with a letter outside this PC's code
    # page, and a user name in another script puts one in every path here.
    if (-not (Test-Path -LiteralPath $Lnk)) { [System.IO.File]::WriteAllBytes($Lnk, [byte[]]@()) }
    $shell = New-Object -ComObject Shell.Application
    $sc = $shell.Namespace((Split-Path -Parent $Lnk)).ParseName((Split-Path -Leaf $Lnk)).GetLink
    $sc.Path = $Target
    $sc.Arguments = $Arguments
    $sc.WorkingDirectory = $Root
    $ico = Update-ShortcutIcon
    if ($ico) { $sc.SetIconLocation($ico, 0) }
    $sc.Description = $Description
    $sc.Save($Lnk)
}

# The desktop and the Start menu. Windows gives an empty path for a folder that
# is gone, such as a desktop OneDrive had when it was removed.
function Get-ShortcutFolders {
    return [Environment]::GetFolderPath("Desktop"), [Environment]::GetFolderPath("Programs") | Where-Object { $_ }
}

function New-DesktopShortcut {
    # On the desktop and in the Start menu, to the window's own exe, so
    # double-clicking opens the app and pinning it pins the window the taskbar
    # shows. Older installs also had a terminal shortcut, which goes.
    $exe = Get-AppExe
    if (-not $exe) { Warn "overseer.exe is missing, so there are no shortcuts to make."; return }
    $made = @()
    foreach ($dir in Get-ShortcutFolders) {
        try {
            Set-OverseerShortcut -Lnk (Join-Path $dir "Valorant Overseer.lnk") -Target $exe -Arguments "" -Description "Valorant Overseer"
            $terminal = Join-Path $dir "Valorant Overseer (terminal).lnk"
            if (Test-Path $terminal) { Remove-Item -Force -LiteralPath $terminal }
            $made += if ($dir -eq [Environment]::GetFolderPath("Programs")) { "in the Start menu" } else { "on the desktop" }
        }
        catch { Warn "Couldn't make the shortcut in $dir ($($_.Exception.Message))." }
    }
    if ($made.Count -gt 0) { Ok "Overseer is ready to open $($made -join ' and '). Right-click the running app on the taskbar and pick Pin to taskbar to keep it there." }
}

# Settings > Apps lists what is in this key, under the current user so it
# needs no admin rights. Its Uninstall button runs uninstall.ps1.
$UninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\ValorantOverseer"

# What the app keeps outside its folder: where the window and setup sat on
# screen and setup's log, and the offline chat's certificate, state, and log. A
# folder that is the install, or holds it, is left out, since the player's notes
# are in there. Join-Path isn't used, as it throws for a drive that isn't there.
# $OutsideParent goes only once it is empty, because another copy of Overseer
# can be in it, notes and all.
$OutsideParent = "$env:LOCALAPPDATA\Valorant Overseer"
$OutsideFolders = @(
    "$env:APPDATA\valorant-overseer",
    "$env:APPDATA\Valorant Overseer setup",
    "$OutsideParent\offline"
) | Where-Object {
    $outside = "$_\"
    -not ($Roots | Where-Object { "$_\".StartsWith($outside, [StringComparison]::OrdinalIgnoreCase) })
}

# The command the Uninstall button runs. It is uninstall.ps1 while that is
# there. It can't be once somebody has deleted or moved the folder, so the
# command then clears this entry, AppData and the shortcuts that lead nowhere by
# itself. It uses only single quotes inside, since all of it sits in one
# double-quoted argument, and [char]34 where cmd needs a double one. Windows
# may cut off one longer than 2,048 characters, so the folder is in it only once.
function Get-UninstallCommand {
    # PowerShell also ends a string at a curly apostrophe, which this doubles.
    $quote = { param([string]$Text) "'" + [System.Management.Automation.Language.CodeGeneration]::EscapeSingleQuotedStringContent($Text) + "'" }
    $outside = foreach ($folder in $OutsideFolders) {
        $name = if ($folder.StartsWith("$env:APPDATA\")) { "APPDATA" } else { "LOCALAPPDATA" }
        "(`$env:$name+$(& $quote $folder.Substring([Environment]::GetEnvironmentVariable($name).Length)))"
    }
    $lines = @(
        "`$r=$(& $quote $Root.TrimEnd('\'))"
        "`$s=`$r+'\scripts\uninstall.ps1'"
        "if (Test-Path -LiteralPath `$s) { & `$s; exit `$LASTEXITCODE }"
        "foreach (`$n in 0,5) { sleep `$n; `$p=@(Get-CimInstance Win32_Process); `$h=@(`$p | where { `$_.Name -match '^pythonw?[.]exe`$' -and `$_.CommandLine -match 'offline_launch[.]py' }); if (-not `$h) { break }; if ((`$p.Name -match '^(RiotClient|VALORANT(-Win64|[.]exe))')) { `$null=Read-Host 'Quit VALORANT and the Riot Client, then try again. Press Enter to close'; exit 1 } }"
        "foreach (`$x in `$h) { kill `$x.ProcessId -Force -ea 0 }"
        "`$a=`$env:LOCALAPPDATA+'\Valorant Overseer'"
        "Remove-Item -LiteralPath $(& $quote $UninstallKey) -Recurse -Force -ea 0"
        "foreach (`$d in @($($outside -join ','))) { if (Test-Path -LiteralPath `$d) { cmd.exe /d /c rd /s /q ([char]34+`$d+[char]34) } }"
        "try { if (-not [IO.Directory]::GetFileSystemEntries(`$a)) { [IO.Directory]::Delete(`$a) } } catch { }"
        "`$w=New-Object -ComObject WScript.Shell"
        "foreach (`$d in [Environment]::GetFolderPath('Desktop'),[Environment]::GetFolderPath('Programs'),(`$env:APPDATA+'\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar')) { if (`$d) { Get-ChildItem -LiteralPath `$d -Filter 'Valorant Overseer*.lnk' -ea 0 | where { `$t=try { `$w.CreateShortcut(`$_.FullName).TargetPath } catch { '' }; -not `$t -or `$t.StartsWith(`$r+'\','OrdinalIgnoreCase') -or -not (Test-Path -LiteralPath `$t) } | Remove-Item -Force } }"
        "`$null=Read-Host 'The uninstaller was already gone, so this only removed what Overseer left in Windows. Press Enter to close'"
    )
    $ps = Join-Path $env:SystemRoot "System32\WindowsPowerShell\v1.0\powershell.exe"
    return "`"$ps`" -NoProfile -ExecutionPolicy Bypass -Command `"$($lines -join '; ')`""
}

function Register-Uninstall {
    if (Test-Path -LiteralPath (Join-Path $Root ".git")) { return }
    try {
        New-Item -Path $UninstallKey -Force | Out-Null
        $values = @{
            DisplayName     = "Valorant Overseer"
            DisplayVersion  = (Get-AppVersion)
            DisplayIcon     = (Join-Path $Root "assets\overseer.ico")
            InstallLocation = $Root
            UninstallString = (Get-UninstallCommand)
        }
        foreach ($k in $values.Keys) { New-ItemProperty -Path $UninstallKey -Name $k -Value $values[$k] -PropertyType String -Force | Out-Null }
        foreach ($k in @("NoModify", "NoRepair")) { New-ItemProperty -Path $UninstallKey -Name $k -Value 1 -PropertyType DWord -Force | Out-Null }
        Ok "Listed in Settings > Apps, where it can be uninstalled."
    }
    catch { Warn "Couldn't list it in Settings > Apps ($($_.Exception.Message))." }
}

function Unregister-Uninstall {
    $entry = Get-ItemProperty -Path $UninstallKey -ErrorAction SilentlyContinue
    if (-not $entry) { return }
    $where = [string]$entry.InstallLocation
    $gone = (-not $where) -or -not [System.IO.File]::Exists([System.IO.Path]::Combine($where, "scripts\uninstall.ps1"))
    if ($gone -or $Roots -contains $where) { Remove-Item -Path $UninstallKey -Recurse -Force }
}
