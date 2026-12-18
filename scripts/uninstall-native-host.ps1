$ErrorActionPreference = "Stop"
$hostName = "com.tarek.zanshin"
$registryPaths = @(
    "HKCU:\Software\Google\Chrome\NativeMessagingHosts\$hostName",
    "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\$hostName"
)
foreach ($registryPath in $registryPaths) {
    if (Test-Path $registryPath) {
        Remove-Item -Path $registryPath -Recurse -Force
    }
}
$installDirectory = Join-Path $env:LOCALAPPDATA "Zanshin\NativeMessaging"
if (Test-Path $installDirectory) {
    Remove-Item -Path $installDirectory -Recurse -Force
}
Write-Host "Zanshin Native Messaging host uninstalled. Your Zanshin app data was not changed."
