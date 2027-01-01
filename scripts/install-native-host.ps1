param(
    # Pinned ID derived from the `key` in extension/manifest.json. The app
    # registers this itself at startup; the parameter remains for legacy
    # unpacked loads registered by hand.
    [string[]]$ExtensionId = @("ieebkimalkobjnkhagllclndigjcohcj"),

    [string]$HostExecutablePath
)

$ErrorActionPreference = "Stop"
$hostName = "com.tarek.zanshin"
$firefoxAddonId = "zanshin-focus-guard@zanshin.local"
$installDirectory = Join-Path $env:LOCALAPPDATA "Zanshin\NativeMessaging"
$hostPath = Join-Path $installDirectory "zanshin-native-host.exe"
$manifestPath = Join-Path $installDirectory "$hostName.json"
$firefoxManifestPath = Join-Path $installDirectory "$hostName.firefox.json"

$chromiumIds = @($ExtensionId | ForEach-Object { "$_".Trim() } | Where-Object { $_ } | Select-Object -Unique)
foreach ($id in $chromiumIds) {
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
$utf8NoBom = [System.Text.UTF8Encoding]::new($false)
# Registration must not drop Chromium IDs registered earlier (e.g. legacy
# unpacked loads): the native host authorizes against this file on every
# request. Merge any existing IDs with the requested ones.
$existingAllowedPath = Join-Path $installDirectory "allowed-extension-ids.txt"
if (Test-Path -LiteralPath $existingAllowedPath) {
    $existingIds = @(Get-Content -LiteralPath $existingAllowedPath | ForEach-Object { "$_".Trim() } | Where-Object { $_ -match '^[a-p]{32}$' })
    $chromiumIds = @($chromiumIds + $existingIds | Select-Object -Unique)
}
$allowedIds = @($chromiumIds + @($firefoxAddonId) | Select-Object -Unique)
Set-Content -LiteralPath (Join-Path $installDirectory "allowed-extension-ids.txt") -Value $allowedIds -Encoding ascii

if ($chromiumIds.Count -gt 0) {
    $manifest = @{
        name = $hostName
        description = "Zanshin focus-session website enforcement"
        path = $hostPath
        type = "stdio"
        allowed_origins = @($chromiumIds | ForEach-Object { "chrome-extension://$_/" })
    }
    $manifestJson = $manifest | ConvertTo-Json -Depth 4
    [System.IO.File]::WriteAllText($manifestPath, $manifestJson, $utf8NoBom)

    $registryPaths = @(
        "HKCU:\Software\Google\Chrome\NativeMessagingHosts\$hostName",
        "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\$hostName",
        "HKCU:\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\$hostName",
        "HKCU:\Software\Opera Software\Opera Stable\NativeMessagingHosts\$hostName",
        "HKCU:\Software\ArcBrowser\Arc\NativeMessagingHosts\$hostName"
    )
    foreach ($registryPath in $registryPaths) {
        New-Item -Path $registryPath -Force | Out-Null
        Set-Item -Path $registryPath -Value $manifestPath
    }
}

$firefoxManifest = @{
    name = $hostName
    description = "Zanshin focus-session website enforcement"
    path = $hostPath
    type = "stdio"
    allowed_extensions = @($firefoxAddonId)
}
$firefoxManifestJson = $firefoxManifest | ConvertTo-Json -Depth 4
[System.IO.File]::WriteAllText($firefoxManifestPath, $firefoxManifestJson, $utf8NoBom)
$firefoxRegistryPath = "HKCU:\Software\Mozilla\NativeMessagingHosts\$hostName"
New-Item -Path $firefoxRegistryPath -Force | Out-Null
Set-Item -Path $firefoxRegistryPath -Value $firefoxManifestPath

Write-Host "Zanshin Native Messaging host installed."
if ($chromiumIds.Count -gt 0) {
    Write-Host "Registered Chromium extension IDs: $($chromiumIds -join ', ')"
    Write-Host "Chromium browsers: Chrome, Edge, Brave, Opera, Arc."
} else {
    Write-Host "No Chromium extension IDs were provided; Chromium browser registrations were left unchanged."
}
Write-Host "Firefox add-on ID: $firefoxAddonId"
Write-Host "Restart the browser after loading the extension."
