# Asks each program in $Names that runs from one of $Folders to close, as its
# own close button does, and gives the name of one that stays open. It can have
# work in it that isn't saved, so none with a window is ended by force. Setup
# runs this file from inside its own exe, so nothing here comes from common.ps1.
function Close-OverseerApp([string[]]$Folders, [string[]]$Names, [int]$Spare = 0) {
    $open = @(Get-Process -Name $Names -ErrorAction SilentlyContinue | Where-Object {
            $_.Id -ne $Spare -and $_.Path -and $Folders -contains (Split-Path -Parent $_.Path)
        })
    if ($open.Count -eq 0) { return }
    try {
        Add-Type -Namespace Overseer -Name Window -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode)]
public static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string kind, string title);
[DllImport("user32.dll")]
public static extern uint GetWindowThreadProcessId(IntPtr window, out uint id);
[DllImport("user32.dll")]
public static extern bool PostMessageW(IntPtr window, uint message, IntPtr w, IntPtr l);
'@
    }
    catch { return $open[0].Name }
    # By its title, since CloseMainWindow takes the first window it sees, which is
    # the overlay when that is up and a helper of winit's when this is minimized.
    $asked = @()
    foreach ($title in "Valorant Overseer", "Valorant Overseer Setup") {
        $window = [IntPtr]::Zero
        while (($window = [Overseer.Window]::FindWindowExW([IntPtr]::Zero, $window, "Window Class", $title)) -ne [IntPtr]::Zero) {
            $id = [uint32]0
            $null = [Overseer.Window]::GetWindowThreadProcessId($window, [ref]$id)
            if ($open.Id -notcontains $id) { continue }
            $null = [Overseer.Window]::PostMessageW($window, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
            $asked += [int]$id
        }
    }
    foreach ($process in $open | Where-Object { $asked -contains $_.Id }) {
        if (-not $process.WaitForExit(8000)) { return $process.Name }
    }
    foreach ($process in $open | Where-Object { -not $_.HasExited }) {
        Stop-Process -InputObject $process -Force -ErrorAction SilentlyContinue
        $null = $process.WaitForExit(10000)
    }
}

# The offline helper is the chat server that an open Riot Client was given, and
# every copy of Overseer shares the one. While a Riot program could be using it,
# this gives the reason to stop. It ends one that has none, after a second look,
# since a launch has no Riot program running for about three seconds.
function Close-OfflineHelper {
    foreach ($wait in 0, 5) {
        Start-Sleep -Seconds $wait
        $running = @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue)
        $helpers = @($running | Where-Object { $_.Name -match '^pythonw?\.exe$' -and $_.CommandLine -match 'offline_launch\.py' })
        if ($helpers.Count -eq 0) { return }
        if (@($running | Where-Object { $_.Name -match '^(RiotClient|VALORANT(-Win64|\.exe))' }).Count -gt 0) {
            return "Appear Offline is still running for the Riot Client. Quit VALORANT and the Riot Client (from its tray icon too), then try again."
        }
    }
    foreach ($helper in $helpers) { Stop-Process -Id $helper.ProcessId -Force -ErrorAction SilentlyContinue }
}
