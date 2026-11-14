<#
.SYNOPSIS
  Add or remove the Windows Defender Firewall rules QTONZ CONNECT needs.

.DESCRIPTION
  The .exe installer adds these rules itself. Use this script when the application
  was installed from the .msi (for example through Group Policy or a deployment
  tool), or to repair the rules. Run it elevated, or as a computer startup script.

  The rules allow inbound traffic to the application on the Domain and Private
  profiles. They are tied to the program, not to port numbers.

.PARAMETER Remove
  Remove the rules instead of adding them.

.PARAMETER Program
  Path of the application. Defaults to the per-machine install location.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File firewall-rules.ps1

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File firewall-rules.ps1 -Remove
#>
[CmdletBinding()]
param(
    [switch]$Remove,
    [string]$Program = (Join-Path $env:ProgramFiles 'QTONZ CONNECT\qtonz-connect.exe')
)

$ErrorActionPreference = 'Stop'

$principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Error 'Run this script as Administrator.'
    exit 1
}

$rules = @(
    @{ Name = 'QTONZ CONNECT (UDP discovery)'; Protocol = 'UDP';
       Description = 'Lets other QTONZ CONNECT devices on the office network find this computer.' },
    @{ Name = 'QTONZ CONNECT (TCP messaging and files)'; Protocol = 'TCP';
       Description = 'Lets other QTONZ CONNECT devices on the office network send messages and files to this computer.' }
)

foreach ($r in $rules) {
    # Always remove first: no duplicates, no rule left pointing at an old path.
    Get-NetFirewallRule -DisplayName $r.Name -ErrorAction SilentlyContinue | Remove-NetFirewallRule
}

if ($Remove) {
    Write-Output 'QTONZ CONNECT firewall rules removed.'
    exit 0
}

if (-not (Test-Path -LiteralPath $Program)) {
    Write-Error "The application was not found at '$Program'. Pass -Program with its path."
    exit 2
}

foreach ($r in $rules) {
    New-NetFirewallRule -DisplayName $r.Name -Description $r.Description -Direction Inbound -Action Allow `
        -Protocol $r.Protocol -Program $Program -Profile Domain, Private -Enabled True | Out-Null
}
Write-Output "QTONZ CONNECT firewall rules added for '$Program' (Domain and Private profiles)."
