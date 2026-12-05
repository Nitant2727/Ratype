# Installs the latest ratype release binary on Windows (PowerShell 5.1 or 7).
$ErrorActionPreference = 'Stop'

$base = $env:RATYPE_BASE_URL
if (-not $base) { $base = 'https://github.com/Nitant2727/Ratype/releases/latest/download' }
$customDir = [bool]$env:RATYPE_INSTALL_DIR
if ($customDir) { $dir = $env:RATYPE_INSTALL_DIR } else { $dir = Join-Path $env:LOCALAPPDATA 'Programs\ratype' }
$asset = 'ratype-x86_64-pc-windows-msvc.zip'

# PowerShell 5.1 does not always offer TLS 1.2, which GitHub requires.
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$tmp = Join-Path ([IO.Path]::GetTempPath()) ('ratype-' + [guid]::NewGuid())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    $zip = Join-Path $tmp $asset
    $web = New-Object System.Net.WebClient
    $web.DownloadFile("$base/$asset", $zip)
    $web.DownloadFile("$base/$asset.sha256", "$zip.sha256")

    $expected = ((Get-Content -Raw "$zip.sha256").Trim() -split '\s+')[0]
    $actual = (Get-FileHash -Algorithm SHA256 $zip).Hash
    if ($actual -ne $expected) {
        Write-Error 'ratype: checksum mismatch, nothing installed'
    }

    Expand-Archive -Path $zip -DestinationPath (Join-Path $tmp 'out')
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $exe = Join-Path (Resolve-Path $dir).Path 'ratype.exe'
    Copy-Item (Join-Path $tmp 'out\ratype.exe') $exe -Force
} finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}

Write-Host "installed $(& $exe --version) to $exe"

# Appends $dir to a user environment value unless it is already there. Works on the raw
# registry value so %VAR% entries and the value's type are kept. Returns whether it added it.
function Add-UserPath($dir, $valueName) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    try {
        $raw = $key.GetValue($valueName, '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        $kind = [Microsoft.Win32.RegistryValueKind]::ExpandString
        if ($key.GetValueNames() -contains $valueName) { $kind = $key.GetValueKind($valueName) }
        $want = $dir.TrimEnd('\')
        foreach ($entry in $raw -split ';') {
            if ([Environment]::ExpandEnvironmentVariables($entry).TrimEnd('\') -eq $want) { return $false }
        }
        if ($raw -and -not $raw.EndsWith(';')) { $raw += ';' }
        $key.SetValue($valueName, $raw + $dir, $kind)
    } finally {
        $key.Close()
    }
    # The registry write alone does not tell running programs; setting a user variable through
    # .NET broadcasts WM_SETTINGCHANGE, so set and delete a throwaway one.
    [Environment]::SetEnvironmentVariable('RATYPE_PATH_UPDATED', '1', 'User')
    [Environment]::SetEnvironmentVariable('RATYPE_PATH_UPDATED', $null, 'User')
    return $true
}

if (-not $customDir) {
    if (Add-UserPath $dir 'Path') {
        Write-Host "added $dir to your user PATH; open a new terminal to use ratype"
    }
}
