# Adds AB+ to "Open with" for the current user, its addresses (abplus:), and `abp` to the PATH. Nobody has run this yet.
#   powershell -ExecutionPolicy Bypass -File register.ps1            adds them, for the folder that this file is in
#   powershell -ExecutionPolicy Bypass -File register.ps1 -Remove    takes them away again
# It changes no default app. Settings > Apps > Default apps does that.
param([switch]$Remove)
$ErrorActionPreference = "Stop"
$exe = Join-Path $PSScriptRoot "abp.exe"
$classes = "HKCU:\Software\Classes"
$kind = "ABplus.File"
$types = "@TYPES@".Split(" ")

function Set-Key($path, $name, $value) {
    if (-not (Test-Path -LiteralPath $path)) { New-Item -Path $path -Force | Out-Null }
    Set-ItemProperty -LiteralPath $path -Name $name -Value $value
}

$path = [Environment]::GetEnvironmentVariable("Path", "User")
$folders = @("$path".Split(";") | Where-Object { $_ -and $_ -ne $PSScriptRoot })

if ($Remove) {
    foreach ($key in "$classes\$kind", "$classes\Applications\abp.exe", "$classes\abplus", "HKCU:\Software\ABplus") {
        if (Test-Path -LiteralPath $key) { Remove-Item -LiteralPath $key -Recurse }
    }
    Remove-ItemProperty -Path "HKCU:\Software\RegisteredApplications" -Name "AB+" -ErrorAction SilentlyContinue
    foreach ($type in $types) {
        Remove-ItemProperty -LiteralPath "$classes\.$type\OpenWithProgids" -Name $kind -ErrorAction SilentlyContinue
    }
    [Environment]::SetEnvironmentVariable("Path", ($folders -join ";"), "User")
    Write-Host "AB+ is no longer registered. Its files are still in $PSScriptRoot."
    exit
}

if (-not (Test-Path -LiteralPath $exe)) { throw "abp.exe has to be in the folder of this script." }
$open = "`"$exe`" `"%1`""
Set-Key "$classes\$kind" "(default)" "File for AB+"
Set-Key "$classes\$kind\shell\open\command" "(default)" $open
Set-Key "$classes\Applications\abp.exe" "FriendlyAppName" "AB+"
Set-Key "$classes\Applications\abp.exe\shell\open\command" "(default)" $open
Set-Key "$classes\abplus" "(default)" "URL:AB+"
Set-Key "$classes\abplus" "URL Protocol" ""
Set-Key "$classes\abplus\shell\open\command" "(default)" $open
$about = "HKCU:\Software\ABplus\Capabilities"
Set-Key $about "ApplicationName" "AB+"
Set-Key $about "ApplicationDescription" "Opens any file and shows what is in it"
foreach ($type in $types) {
    Set-Key "$classes\Applications\abp.exe\SupportedTypes" ".$type" ""
    Set-Key "$classes\.$type\OpenWithProgids" $kind ""
    Set-Key "$about\FileAssociations" ".$type" $kind
}
Set-Key "HKCU:\Software\RegisteredApplications" "AB+" "Software\ABplus\Capabilities"
[Environment]::SetEnvironmentVariable("Path", (($folders + $PSScriptRoot) -join ";"), "User")
Write-Host "AB+ is registered from $PSScriptRoot. Run this again after moving the folder."
