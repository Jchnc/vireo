# Marks where each prompt, command and output start and how a command ended, for the terminal to
# show them as blocks. It runs after the profile, so it wraps the prompt the profile set up.
# Written for Windows PowerShell 5.1 and PowerShell 7.

if ($Global:__VireoIntegrated -or -not (Get-Module PSReadLine)) { return }
$Global:__VireoIntegrated = $true

# The word the terminal gave this shell to end the marks that carry text with, so that output of a
# program cannot pass for them. It is kept out of the environment of what the shell starts.
$Global:__VireoNonce = $env:VIREO_MARK_NONCE
Remove-Item Env:VIREO_MARK_NONCE -ErrorAction SilentlyContinue

$Global:__VireoMinimal = $env:VIREO_PROMPT -ne 'shell'
$Global:__VireoOriginalPrompt = $function:prompt
$Global:__VireoRunning = $false
$Global:__VireoLastError = $null
$Global:__VireoArrow = [string][char]0x203A

function Global:__Vireo-Mark([string]$Text) {
    [string][char]27 + ']' + $Text + [string][char]7
}

# What goes into a mark: a backslash, a semicolon and the characters below a space as \x and two
# hexadecimal digits, which keeps the text from ending the mark or splitting it.
function Global:__Vireo-Escape([string]$Value) {
    $builder = New-Object System.Text.StringBuilder
    foreach ($c in $Value.ToCharArray()) {
        $code = [int]$c
        if ($code -eq 92) { [void]$builder.Append('\\') }
        elseif ($code -eq 59 -or $code -lt 32) { [void]$builder.Append('\x' + $code.ToString('x2')) }
        else { [void]$builder.Append($c) }
    }
    $builder.ToString()
}

function Global:prompt {
    $succeeded = $?
    $native = $global:LASTEXITCODE
    $newest = $null
    if ($global:Error.Count -gt 0) { $newest = $global:Error[0] }

    $text = ''
    if ($Global:__VireoRunning) {
        $Global:__VireoRunning = $false
        $code = 0
        if (-not $succeeded) {
            # A native program that failed left its code and no error, or in PowerShell 7 with
            # $PSNativeCommandUseErrorActionPreference an error that only tells its code; anything
            # else is a 1.
            $code = 1
            if ($native -is [int] -and $native -ne 0) {
                if ([object]::ReferenceEquals($newest, $Global:__VireoLastError)) {
                    $code = $native
                } elseif ($newest -is [System.Management.Automation.ErrorRecord] -and $newest.Exception.GetType().Name -eq 'NativeCommandExitException') {
                    $code = $native
                }
            }
        }
        $text += __Vireo-Mark "133;D;$code"
    }
    $Global:__VireoLastError = $newest

    if ($PWD.Provider.Name -eq 'FileSystem') {
        $text += __Vireo-Mark ('633;P;Cwd=' + (__Vireo-Escape $PWD.ProviderPath) + ';' + $Global:__VireoNonce)
    }
    $text += __Vireo-Mark '133;A'
    if ($Global:__VireoMinimal) {
        $text += $Global:__VireoArrow + ' '
    } else {
        $text += & $Global:__VireoOriginalPrompt
    }
    $text += __Vireo-Mark '133;B'

    $global:LASTEXITCODE = $native
    $text
}

# Reading the line is where a command is entered: its text and the start of its output are known
# once the read returns.
$Global:__VireoReadLine = $function:PSConsoleHostReadLine
function Global:PSConsoleHostReadLine {
    $line = & $Global:__VireoReadLine
    if (-not [string]::IsNullOrWhiteSpace($line)) {
        $Global:__VireoRunning = $true
        [Console]::Write((__Vireo-Mark '133;C') + (__Vireo-Mark ('633;E;' + (__Vireo-Escape ([string]$line)) + ';' + $Global:__VireoNonce)))
    }
    $line
}
