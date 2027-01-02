# Installs an older version, updates it with the MSI given, and goes back, as ProjectCraft does on Windows.
# For a computer without ProjectCraft, as an administrator: package.yml runs it on a fresh runner.
param([Parameter(Mandatory)][string]$Msi)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3
$work = Join-Path ([IO.Path]::GetTempPath()) 'projectcraft-check-update'
New-Item -ItemType Directory -Force $work | Out-Null
$folder = Join-Path $env:SystemDrive 'Craft Tools\ProjectCraft'
$policy = 'HKLM:\SOFTWARE\Policies\ProjectCraft'

function Installed {
  Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*' | Where-Object { $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -eq 'ProjectCraft' }
}
function Install([string[]]$Arguments) {
  $log = Join-Path $work 'install.log'
  $p = Start-Process msiexec.exe -ArgumentList ($Arguments + @('/passive', '/norestart', '/l*v', "`"$log`"")) -Wait -PassThru
  if ($p.ExitCode -notin 0, 3010) { Get-Content $log -Tail 60; throw "msiexec $Arguments failed ($($p.ExitCode))" }
}
function Check([string]$Version) {
  $there = @(Installed)
  if ($there.Count -ne 1 -or $there[0].DisplayVersion -ne $Version) { throw "installed: $($there.DisplayVersion), not $Version alone" }
  if (-not (Test-Path (Join-Path $folder 'projectcraft.exe'))) { throw "$Version isn't in $folder" }
  if (Test-Path (Join-Path $env:ProgramFiles 'ProjectCraft\projectcraft.exe')) { throw "$Version went to the usual folder" }
  Write-Output "$Version is installed, in $folder"
}

# The same package as an older product: its version, and codes of its own.
$older = Join-Path $work 'older.msi'
Copy-Item $Msi $older -Force
$installer = New-Object -ComObject WindowsInstaller.Installer
$db = $installer.OpenDatabase($older, 1)
function Change([string]$Sql) {
  $view = $db.OpenView($Sql)
  $view.Execute()
  $view.Close()
}
$view = $db.OpenView("SELECT ``Value`` FROM ``Property`` WHERE ``Property`` = 'ProductVersion'")
$view.Execute()
$version = $view.Fetch().StringData(1)
$view.Close()
Change "UPDATE ``Property`` SET ``Value`` = '0.0.1' WHERE ``Property`` = 'ProductVersion'"
Change "UPDATE ``Property`` SET ``Value`` = '$([guid]::NewGuid().ToString('B').ToUpper())' WHERE ``Property`` = 'ProductCode'"
$summary = $db.SummaryInformation(1)
$summary.Property(9) = [guid]::NewGuid().ToString('B').ToUpper()
$summary.Persist()
$db.Commit()
$view = $summary = $db = $installer = $null
[GC]::Collect(); [GC]::WaitForPendingFinalizers()

Install '/i', "`"$older`"", "INSTALLFOLDER=`"$folder`"", 'DISABLEAUTOMATICUPDATES=1'
Check '0.0.1'
if ((Get-ItemProperty $policy).DisableAutomaticUpdates -ne 1) { throw 'the policy was not set' }
Install '/i', "`"$Msi`""
Check $version
Install '/i', "`"$older`""
Check '0.0.1'
Install '/x', @(Installed)[0].PSChildName
if (@(Installed).Count -ne 0 -or (Test-Path (Join-Path $folder 'projectcraft.exe'))) { throw 'something is left' }
if ((Test-Path $policy) -and (Get-ItemProperty $policy).PSObject.Properties['DisableAutomaticUpdates']) { throw 'the policy is left' }
Write-Output 'updated, gone back and removed'
