# Checks the Windows release the way a person meets it: installs the installer silently, looks for
# what it should have put in place, starts Vireo from the Start menu entry's program and from the
# `vireo` command of a new terminal, reads what that command writes to a file and a pipe and the
# exit codes it ends with, installs again over the copy as an update does, and removes it; then
# unpacks the portable zip and runs that. Each copy that is started is shown a small project, a page in the browser tab and the
# web page of an extension, and a picture of its window is saved after each.
#
#   windows.ps1 -Dist <folder with the files of the release> -Version <version> -Out <folder>
#
# The pictures and the logs of each run are written to the output folder, which the workflow
# keeps. Anything that is not as it should be stops the script with a message.

param(
    [Parameter(Mandatory)] [string] $Dist,
    [Parameter(Mandatory)] [string] $Version,
    [Parameter(Mandatory)] [string] $Out
)

$ErrorActionPreference = 'Stop'
# Where a failure came from, which the message of an error does not say.
trap {
    Write-Host "::error::$($_.Exception.Message)"
    Write-Host $_.InvocationInfo.PositionMessage
    Write-Host $_.ScriptStackTrace
    exit 1
}
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$temp = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { (Get-Item $env:TEMP).FullName }
$work = Join-Path $temp 'package-check'
New-Item -ItemType Directory -Force $work, $Out | Out-Null
. (Join-Path $PSScriptRoot 'window.ps1')

$appId = '{B5E1C7A4-3F0D-4C86-9A52-6D1E8F47A9C3}_is1'
$uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$appId"
$port = 8123

function Check([bool] $Condition, [string] $Message) {
    if (-not $Condition) { throw $Message }
    Write-Host "ok: $Message"
}

function Start-Group([string] $Title) { Write-Host "::group::$Title" }
function Stop-Group { Write-Host "::endgroup::" }

# Waits until the log has a line that matches the pattern, for at most the given time (30 seconds
# by default). A runner that is slow is no failure; something that never comes is, and the check
# that follows says so.
function Wait-Log([string] $Path, [string] $Pattern, [int] $Seconds = 30) {
    $until = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $until) {
        if ([string](Get-Content $Path -Raw) -match $Pattern) { return $true }
        Start-Sleep -Milliseconds 500
    }
    return $false
}

# What a file holds, without its last line break; nothing for a file that is empty.
function Read-Text([string] $Path) {
    $text = Get-Content $Path -Raw
    if ($null -eq $text) { return "" }
    return $text.Trim()
}

# What a shell started now would have as its PATH: the machine's and the user's, as the registry
# keeps them, which is where the installer wrote.
function Get-FreshPath {
    $machine = [Environment]::GetEnvironmentVariable('Path', 'Machine')
    $user = [Environment]::GetEnvironmentVariable('Path', 'User')
    return "$machine;$user"
}

# Runs `cmd /c <command>` as a new terminal would, with the PATH the installer wrote, and gives
# what it printed (the output and the error output, in a file that the shell opened for them, as
# a script redirects them) and the exit code it ended with.
function Invoke-NewShell([string] $Command) {
    $saved = $env:Path
    $env:Path = Get-FreshPath
    $file = Join-Path $work 'shell.txt'
    Remove-Item $file -ErrorAction SilentlyContinue
    try {
        $line = '"' + $Command + ' > "' + $file + '" 2>&1"'
        $shell = Start-Process -FilePath cmd.exe -ArgumentList '/d', '/s', '/c', $line -Wait -NoNewWindow -PassThru
    } finally {
        $env:Path = $saved
    }
    $text = ''
    if (Test-Path $file) { $text = Read-Text $file }
    return [pscustomobject]@{ Text = $text; Code = $shell.ExitCode }
}

# What `<exe> --version` says.
function Get-ProgramVersion([string] $Exe) {
    $file = Join-Path $work 'version.txt'
    Start-Process -FilePath $Exe -ArgumentList '--version' -Wait -NoNewWindow -RedirectStandardOutput $file
    return Read-Text $file
}

# Gives the page of the browser tab to the smoke test, from a folder of its own.
function Start-PageServer([string] $Folder) {
    $python = (Get-Command python -ErrorAction Stop).Source
    return Start-Process -FilePath $python -ArgumentList '-m', 'http.server', "$port", '--bind', '127.0.0.1', '--directory', "`"$Folder`"" -PassThru -WindowStyle Hidden
}

# A fresh project, and a fresh configuration folder that holds the example extensions the check
# shows: the one that draws with the elements of Vireo and the one that is a web page.
function New-Sandbox([string] $Label, [bool] $FirstRun = $false) {
    $root = Join-Path $work $Label
    if (Test-Path $root) { Remove-Item -Recurse -Force $root }
    New-Item -ItemType Directory -Force $root | Out-Null
    $project = Join-Path $root 'project'
    Copy-Item -Recurse (Join-Path $repo 'packaging\check\project') $project
    $config = Join-Path $root 'config'
    $extensions = Join-Path $config 'extensions'
    New-Item -ItemType Directory -Force $extensions | Out-Null
    Copy-Item -Recurse (Join-Path $repo 'examples\extensions\kanban') (Join-Path $extensions 'vireo.kanban')
    Copy-Item -Recurse (Join-Path $repo 'packaging\check\extensions\web-chart') (Join-Path $extensions 'check.web-chart')
    # A person's first run opens the welcome that asks for a look; every other run has said which.
    if (-not $FirstRun) { Set-Content (Join-Path $config 'onboarding.json') '{}' -Encoding ascii }
    return @{ Root = $root; Project = $project; Config = $config }
}

# Starts the program on the project with the sandbox's configuration, shows it a file, a page and
# two extensions' pages, and keeps a picture after each. `Open` starts another launch with an
# argument, as the person's terminal does: it is how the copy that runs is handed a file.
function Test-Run([string] $Label, [string] $Exe, [scriptblock] $Open, [switch] $FirstRun) {
    Start-Group "Run $Label"
    $box = New-Sandbox $Label $FirstRun.IsPresent
    $logs = Join-Path $Out $Label
    New-Item -ItemType Directory -Force $logs | Out-Null
    $stdout = Join-Path $logs 'stdout.log'
    $stderr = Join-Path $logs 'stderr.log'
    $env:VIREO_CONFIG_DIR = $box.Config
    $env:VIREO_LOG = 'debug'
    $server = Start-PageServer (Join-Path $box.Project 'site')
    $vireo = $null
    try {
        $vireo = Start-Process -FilePath $Exe -ArgumentList "`"$($box.Project)`"" -PassThru -RedirectStandardOutput $stdout -RedirectStandardError $stderr
        $window = Wait-Window $vireo
        Start-Sleep -Seconds 6
        Save-Window $window (Join-Path $logs '1-folder.png')
        Check (-not $vireo.HasExited) "$Label shows its window and stays running"
        if ($FirstRun) {
            [void]$vireo.CloseMainWindow()
            Check ($vireo.WaitForExit(20000)) "$Label quits when its window is closed"
            return
        }

        & $Open (Join-Path $box.Project 'src\main.rs')
        Start-Sleep -Seconds 4
        Save-Window $window (Join-Path $logs '2-editor.png')
        Check (-not $vireo.HasExited) "$Label is still running after a file was handed to it"
        $sessions = Get-Content (Join-Path $box.Config 'sessions.log') -Raw
        Check ($sessions -match 'handed 1 path') "$Label was handed the file by another launch"

        & $Open "http://127.0.0.1:$port/index.html"
        Start-Sleep -Seconds 6
        Save-Window $window (Join-Path $logs '3-browser.png')
        Check (-not $vireo.HasExited) "$Label is still running with a page in the browser tab"

        & $Open (Join-Path $box.Project 'launches.chart.json')
        # The page asks its script for the chart and draws what it gets, which the script logs. The
        # picture is taken once that is done, or after the time that is given for it.
        [void](Wait-Log $stdout 'web chart drew 6 bars')
        Start-Sleep -Seconds 2
        Save-Window $window (Join-Path $logs '4-web-extension.png')
        Check (-not $vireo.HasExited) "$Label is still running with the web page of an extension"

        & $Open (Join-Path $box.Project 'welcome.board.json')
        Start-Sleep -Seconds 4
        Save-Window $window (Join-Path $logs '5-board.png')
        Check (-not $vireo.HasExited) "$Label is still running with the page of an extension"

        # The log of the program is on its standard output.
        $log = [string](Get-Content $stdout -Raw)
        Check ($log -match 'web chart drew 6 bars') 'the web page of the extension drew its chart and told the script'
        $crash = Join-Path $box.Config 'crash.log'
        Check (-not ((Test-Path $crash) -and (Get-Item $crash).Length -gt 0)) "$Label has written nothing to crash.log"

        [void]$vireo.CloseMainWindow()
        Check ($vireo.WaitForExit(20000)) "$Label quits when its window is closed"
        Check ($vireo.ExitCode -eq 0) "$Label ended with code 0"
        # A run that ends on its own takes away the crash log it had ready.
        Check (-not (Test-Path $crash)) "$Label left no crash.log"
    } catch {
        if ($vireo -and -not $vireo.HasExited) { Save-Screen (Join-Path $logs 'failure-screen.png') }
        throw
    } finally {
        if ($vireo -and -not $vireo.HasExited) { Stop-Process -Id $vireo.Id -Force }
        if ($server -and -not $server.HasExited) { Stop-Process -Id $server.Id -Force }
        foreach ($name in 'sessions.log', 'crash.log') {
            $path = Join-Path $box.Config $name
            if (Test-Path $path) { Copy-Item $path (Join-Path $logs $name) }
        }
        Remove-Item Env:VIREO_CONFIG_DIR, Env:VIREO_LOG -ErrorAction SilentlyContinue
        Stop-Group
    }
}

# --- The installer -------------------------------------------------------------------------------

$setup = Join-Path $Dist "Vireo-Setup-$Version-x64.exe"
Check (Test-Path $setup) "the installer $setup was built"
Start-Group 'Install'
$install = Start-Process -FilePath $setup -PassThru -Wait -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/CURRENTUSER', '/NORESTART', "/LOG=`"$(Join-Path $Out 'installer.log')`""
Check ($install.ExitCode -eq 0) 'the installer ends with code 0'

$app = Join-Path $env:LOCALAPPDATA 'Programs\Vireo'
$exe = Join-Path $app 'vireo.exe'
Check (Test-Path $exe) 'vireo.exe is in the install folder'
$launcher = Join-Path $app 'bin\vireo.exe'
Check (Test-Path $launcher) 'the vireo command is installed'
Check (-not (Test-Path (Join-Path $app 'bin\vireo.cmd'))) 'no batch file of an earlier release is installed'
foreach ($name in 'LICENSE-MIT', 'LICENSE-APACHE', 'THIRD-PARTY-LICENSES.html', 'unins000.exe') {
    Check (Test-Path (Join-Path $app $name)) "$name is in the install folder"
}

$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Vireo.lnk'
Check (Test-Path $shortcut) 'the Start menu has an entry for Vireo'
$target = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut).TargetPath
Check ($target -eq $exe) "the Start menu entry starts $exe"

$entry = Get-ItemProperty $uninstallKey
Check ($entry.DisplayVersion -eq $Version) "Apps & features lists Vireo $Version"
Check ($entry.DisplayName -eq 'Vireo') 'Apps & features calls it Vireo'

$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
Check ($userPath -split ';' -contains (Join-Path $app 'bin')) 'the vireo command is on the user PATH'
Check (Test-Path 'HKCU:\Software\Classes\Directory\shell\Vireo\command') 'the right-click menu of folders opens Vireo'
Check (Test-Path 'HKCU:\Software\Classes\*\shell\Vireo\command') 'the right-click menu of files opens Vireo'
Check ((Get-ProgramVersion $exe) -eq "Vireo $Version") "the installed program says Vireo $Version"
Check ((Get-ProgramVersion $launcher) -eq "Vireo $Version") "the installed vireo command says Vireo $Version"
Stop-Group

Start-Group 'The vireo command'
$shell = Invoke-NewShell 'where vireo'
Check ($shell.Text -like "*$app\bin\vireo.exe*") 'the new terminal finds vireo in the install folder'
Check (-not ($shell.Text -like '*vireo.cmd*')) 'the new terminal finds no batch file of an earlier release'

# What a script sees of the commands that answer in text: the answer in a file the shell redirected
# to and in a pipe, and the exit codes.
$shell = Invoke-NewShell 'vireo --version'
Check ($shell.Code -eq 0 -and $shell.Text -eq "Vireo $Version") "vireo --version > file writes Vireo $Version and ends with code 0"
$shell = Invoke-NewShell "vireo --version | findstr /c:`"Vireo $Version`""
Check ($shell.Code -eq 0 -and $shell.Text -eq "Vireo $Version") 'vireo --version can be piped'
$shell = Invoke-NewShell 'vireo --help'
Check ($shell.Code -eq 0 -and $shell.Text -match 'Usage: vireo') 'vireo --help prints how it is used'
$shell = Invoke-NewShell 'vireo ext --help'
Check ($shell.Code -eq 0 -and $shell.Text.Length -gt 0) 'vireo ext prints its help and ends with code 0'
$shell = Invoke-NewShell 'vireo update --bogus'
Check ($shell.Code -eq 2 -and $shell.Text -match 'unknown option') 'vireo update with a wrong option ends with code 2 and says why'
# Nothing listens on port 9, and a build without the release key refuses before it asks: either
# way the check failed, which is code 1.
$shell = Invoke-NewShell 'vireo update --check --feed-url http://127.0.0.1:9/feed.json'
Check ($shell.Code -eq 1 -and $shell.Text.Length -gt 0) 'vireo update --check that cannot look ends with code 1 and says why'
$shell = Invoke-NewShell 'vireo --wait'
Check ($shell.Code -ne 0 -and $shell.Text -match 'unknown option') 'vireo with an option it does not know ends with an error and says why'

# What a person sees, which is a window of its own that a script cannot read, so a picture of it
# is kept to be looked at.
$saved = $env:Path
$env:Path = Get-FreshPath
$terminal = Start-Process cmd.exe -ArgumentList '/d', '/k', 'title Vireo in a terminal & vireo --version' -PassThru
$env:Path = $saved
Start-Sleep 4
Save-Screen (Join-Path $Out 'terminal.png')
Stop-Process -Id $terminal.Id -Force
Stop-Group

# The first run of the installed copy, which asks for a look.
Test-Run 'first-run' $exe { param($what) } -FirstRun

# The installed copy, started by its program and handed what comes later by the `vireo` command.
Test-Run 'installed' $exe {
    param($what)
    $shell = Invoke-NewShell "vireo `"$what`""
    Check ($shell.Code -eq 0 -and $shell.Text -eq '') 'the vireo command opens what it is given and gives the terminal back'
}

# --- An update over an earlier release ------------------------------------------------------------

# What an update does: the installer run again, silently, over a copy that has the batch file the
# command was before the launcher replaced it.
Start-Group 'Installing over an earlier release'
$batch = Join-Path $app 'bin\vireo.cmd'
Set-Content $batch '@echo off' -Encoding ascii
$again = Start-Process -FilePath $setup -PassThru -Wait -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/CURRENTUSER', '/NORESTART', "/LOG=`"$(Join-Path $Out 'installer-again.log')`""
Check ($again.ExitCode -eq 0) 'the installer ends with code 0 when it is run over a copy'
Check (-not (Test-Path $batch)) 'the batch file of an earlier release is removed'
Check (Test-Path $launcher) 'the vireo command is still installed'
$shell = Invoke-NewShell 'vireo --version'
Check ($shell.Code -eq 0 -and $shell.Text -eq "Vireo $Version") "vireo --version still writes Vireo $Version"
Check (([Environment]::GetEnvironmentVariable('Path', 'User') -split ';' | Where-Object { $_ -eq (Join-Path $app 'bin') }).Count -eq 1) 'the install folder is on the PATH once'
Stop-Group

# --- Removal ---------------------------------------------------------------------------------------

Start-Group 'Uninstall'
$uninstaller = Join-Path $app 'unins000.exe'
$remove = Start-Process -FilePath $uninstaller -PassThru -Wait -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=`"$(Join-Path $Out 'uninstaller.log')`""
Check ($remove.ExitCode -eq 0) 'the uninstaller ends with code 0'
Start-Sleep -Seconds 3
Check (-not (Test-Path $exe)) 'vireo.exe is gone'
Check (-not (Test-Path (Join-Path $app 'bin'))) 'the vireo command is gone'
Check (-not (Test-Path $shortcut)) 'the Start menu entry is gone'
Check (-not (Test-Path $uninstallKey)) 'Apps & features no longer lists Vireo'
$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
Check (-not ($userPath -split ';' -contains (Join-Path $app 'bin'))) 'the vireo command is off the PATH'
Check (-not (Test-Path 'HKCU:\Software\Classes\Directory\shell\Vireo')) 'the right-click menu of folders is gone'
Check (-not (Test-Path 'HKCU:\Software\Classes\*\shell\Vireo')) 'the right-click menu of files is gone'
Check (-not (Test-Path (Join-Path $env:LOCALAPPDATA 'Programs\Vireo'))) 'the install folder is gone'
Stop-Group

# --- The portable zip ----------------------------------------------------------------------------

Start-Group 'Portable'
$zip = Join-Path $Dist "Vireo-$Version-x64-portable.zip"
Check (Test-Path $zip) "the portable zip $zip was built"
# Not the folder of the run, which starts from nothing.
$unpacked = Join-Path $work 'portable-zip'
if (Test-Path $unpacked) { Remove-Item -Recurse -Force $unpacked }
Expand-Archive $zip $unpacked
$portable = Join-Path $unpacked 'vireo.exe'
Check (Test-Path $portable) 'the zip holds vireo.exe'
Check ((Get-ProgramVersion $portable) -eq "Vireo $Version") "the portable program says Vireo $Version"
$portableCommand = Join-Path $unpacked 'bin\vireo.exe'
Check (Test-Path $portableCommand) 'the zip holds the vireo command in bin'
Check ((Get-ProgramVersion $portableCommand) -eq "Vireo $Version") "the portable vireo command says Vireo $Version"
Stop-Group

# The copy is handed what comes later by its own vireo command.
Test-Run 'portable' $portable {
    param($what)
    $opened = Start-Process -FilePath $portableCommand -ArgumentList "`"$what`"" -Wait -PassThru
    Check ($opened.ExitCode -eq 0) 'the portable vireo command opens what it is given'
}

Write-Host 'Every check of the Windows release passed.'
