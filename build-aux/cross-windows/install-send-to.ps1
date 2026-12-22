# Adds "Lan Mouse" to Explorer's right-click "Send to" menu.
# Run from the folder containing lan-mouse.exe:
#   powershell -ExecutionPolicy Bypass -File install-send-to.ps1
# Remove it again with -Uninstall.
param([switch]$Uninstall)

$sendTo = [Environment]::GetFolderPath('SendTo')
$link = Join-Path $sendTo 'Lan Mouse (other computer).lnk'

if ($Uninstall) {
    Remove-Item -LiteralPath $link -ErrorAction SilentlyContinue
    Write-Host "Removed $link"
    exit 0
}

$exe = Join-Path $PSScriptRoot 'lan-mouse.exe'
if (-not (Test-Path -LiteralPath $exe)) {
    Write-Error "lan-mouse.exe not found next to this script ($exe)"
    exit 1
}

$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut($link)
$shortcut.TargetPath = $exe
$shortcut.Arguments = 'send'        # Explorer appends the selected files
$shortcut.WorkingDirectory = $PSScriptRoot
$shortcut.WindowStyle = 7           # minimized: no console window popping up
$shortcut.IconLocation = "$exe,0"
$shortcut.Description = 'Send files to the Downloads\LanMouse folder of the other computer'
$shortcut.Save()
Write-Host "Created $link -> $exe send"
