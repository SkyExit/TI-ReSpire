param(
    [Parameter(Mandatory)][int]$OldPid,
    [Parameter(Mandatory)][string]$MsiPath,
    [Parameter(Mandatory)][string]$FallbackExe
)

$ErrorActionPreference = 'Stop'
$updateDir = Split-Path -Parent $MsiPath
$updateLog = Join-Path $updateDir 'update.log'
$msiLog = Join-Path $updateDir 'install.log'
$installDir = (Split-Path -Parent $FallbackExe).TrimEnd('\')

function Test-RegisteredInstall($RegistryPath) {
    $registeredDir = (Get-ItemProperty -LiteralPath $RegistryPath -Name InstallDir -ErrorAction SilentlyContinue).InstallDir
    return $registeredDir -and $installDir.Equals(
        $registeredDir.TrimEnd('\'), [StringComparison]::OrdinalIgnoreCase)
}

function Test-MachineInstall {
    if (Test-RegisteredInstall 'HKCU:\Software\TI-ReSpire') { return $false }
    if (Test-RegisteredInstall 'HKLM:\Software\TI-ReSpire') { return $true }

    # Older machine-wide installers predate the InstallDir registry value.
    foreach ($root in @($env:ProgramW6432, $env:ProgramFiles, ${env:ProgramFiles(x86)})) {
        if ($root -and $installDir.StartsWith(
            $root.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)) {
            return $true
        }
    }
    return $false
}

function Test-InstalledCliInUse {
    $cliPath = Join-Path $installDir 'ti-respire-cli.exe'
    foreach ($process in Get-Process -Name 'ti-respire-cli' -ErrorAction SilentlyContinue) {
        if ($cliPath.Equals($process.Path, [StringComparison]::OrdinalIgnoreCase)) {
            return $true
        }
    }
    return $false
}

$result = 1
$message = $null
$shouldRelaunch = $false
try {
    $oldProcess = Get-Process -Id $OldPid -ErrorAction SilentlyContinue
    if ($oldProcess) {
        Wait-Process -InputObject $oldProcess -Timeout 30
    }
    $shouldRelaunch = $true
    $arguments = '/i "{0}" /passive /norestart /L*v "{1}" APPLICATIONFOLDER="{2}"' -f $MsiPath, $msiLog, $installDir
    if (Test-InstalledCliInUse) {
        $installer = $null
        $message = "Die Kommandozeile dieser Installation wird gerade verwendet (zum Beispiel von einem MCP-Client). Starte das Update erneut, sobald die Verbindung beendet ist."
        Set-Content -LiteralPath $updateLog -Value $message
    } elseif (Test-MachineInstall) {
        Set-Content -LiteralPath $updateLog -Value "Updating the machine-wide installation at $installDir"
        $installer = Start-Process msiexec.exe -ArgumentList "$arguments ALLUSERS=1 WixAppFolder=WixPerMachineFolder" -Verb RunAs -Wait -PassThru
    } else {
        Set-Content -LiteralPath $updateLog -Value "Updating the per-user installation at $installDir"
        $installer = Start-Process msiexec.exe -ArgumentList "$arguments ALLUSERS=2 MSIINSTALLPERUSER=1 WixAppFolder=WixPerUserFolder" -Wait -PassThru
    }
    if ($installer) {
        $result = $installer.ExitCode
        Add-Content -LiteralPath $updateLog -Value "Windows Installer exit code: $result"
        if ($result -eq 3010) {
            $message = "Windows muss neu gestartet werden, um das Update abzuschließen.`n`nProtokoll: $msiLog"
        } elseif ($result -ne 0) {
            $message = "Das Update konnte nicht installiert werden (Windows Installer: $result).`n`nProtokoll: $msiLog"
        }
    }
} catch {
    Add-Content -LiteralPath $updateLog -Value $_.Exception.Message -ErrorAction SilentlyContinue
    $message = "Das Update konnte nicht installiert werden.`n`nProtokoll: $updateLog"
}

if ($shouldRelaunch) {
    try {
        Start-Process -FilePath $FallbackExe
    } catch {
        Add-Content -LiteralPath $updateLog -Value $_.Exception.Message -ErrorAction SilentlyContinue
        if ($result -eq 0) { $result = 1 }
        $message = "TI-ReSpire konnte nicht automatisch neu starten.`n`nProtokoll: $updateLog"
    }
}

Remove-Item -LiteralPath $MsiPath, $PSCommandPath -Force -ErrorAction SilentlyContinue
if ($message) {
    Add-Type -AssemblyName System.Windows.Forms
    [void][System.Windows.Forms.MessageBox]::Show($message, 'TI-ReSpire', 'OK', 'Information')
}
exit $result
