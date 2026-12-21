param(
    [Parameter(Mandatory = $true)]
    [string[]]$ExtensionId,

    [string]$HostExecutablePath
)

$ErrorActionPreference = "Stop"
$hostName = "com.tarek.zanshin"
$installDirectory = Join-Path $env:LOCALAPPDATA "Zanshin\NativeMessaging"
$hostPath = Join-Path $installDirectory "zanshin-native-host.exe"
$manifestPath = Join-Path $installDirectory "$hostName.json"

$ids = @($ExtensionId | ForEach-Object { $_.Trim() } | Where-Object { $_ } | Select-Object -Unique)
if ($ids.Count -eq 0) { throw "Provide at least one extension ID." }
foreach ($id in $ids) {
    if ($id -notmatch '^[a-p]{32}$') { throw "Invalid Chromium extension ID: $id" }
}

if (-not $HostExecutablePath) {
    $scriptDirectory = Split-Path -Parent $PSCommandPath
    $candidates = @(
        (Join-Path $scriptDirectory "zanshin-native-host.exe"),
        (Join-Path (Split-Path -Parent $scriptDirectory) "zanshin-native-host.exe"),
        (Join-Path $env:LOCALAPPDATA "Zanshin\zanshin-native-host.exe"),
        (Join-Path $env:ProgramFiles "Zanshin\zanshin-native-host.exe"),
        (Join-Path $scriptDirectory "..\src-tauri\target\release\zanshin-native-host.exe")
    )
    $HostExecutablePath = $candidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
    if (-not $HostExecutablePath) {
        throw "Native host executable not found. Pass -HostExecutablePath, or install the Zanshin desktop app which bundles it."
    }
}

if (-not (Test-Path -LiteralPath $HostExecutablePath -PathType Leaf)) {
    throw "Native host executable not found: $HostExecutablePath"
}
$HostExecutablePath = (Resolve-Path -LiteralPath $HostExecutablePath).Path

New-Item -ItemType Directory -Force -Path $installDirectory | Out-Null
Copy-Item -LiteralPath $HostExecutablePath -Destination $hostPath -Force
Set-Content -LiteralPath (Join-Path $installDirectory "allowed-extension-ids.txt") -Value $ids -Encoding ascii

$manifest = @{
    name = $hostName
    description = "Zanshin focus-session website enforcement"
    path = $hostPath
    type = "stdio"
    allowed_origins = @($ids | ForEach-Object { "chrome-extension://$_/" })
}
$manifestJson = $manifest | ConvertTo-Json -Depth 4
[System.IO.File]::WriteAllText($manifestPath, $manifestJson, [System.Text.UTF8Encoding]::new($false))

$registryPaths = @(
    "HKCU:\Software\Google\Chrome\NativeMessagingHosts\$hostName",
    "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\$hostName"
)
foreach ($registryPath in $registryPaths) {
    New-Item -Path $registryPath -Force | Out-Null
    Set-Item -Path $registryPath -Value $manifestPath
}

Write-Host "Zanshin Native Messaging host installed for Chrome and Edge."
Write-Host "Registered extension IDs: $($ids -join ', ')"
Write-Host "Restart the browser after loading the extension."
