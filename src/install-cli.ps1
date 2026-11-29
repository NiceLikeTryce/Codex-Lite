$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$provider = $env:CODEXLITE_CLI_PROVIDER
$runtime = $env:CODEXLITE_CLI_RUNTIME
if ($provider -notin 'codex','antigravity' -or !(Split-Path -IsAbsolute $runtime)) { throw 'Invalid runtime location.' }
$arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
if ($arch -notin 'AMD64','ARM64') { throw 'Unsupported CPU architecture.' }
$destination = Join-Path $runtime $provider
$relative = if ($provider -eq 'codex') { 'bin/codex.exe' } else { 'agy.exe' }
if (Test-Path -LiteralPath (Join-Path $destination $relative) -PathType Leaf) { exit 0 }
$stage = Join-Path $runtime ('setup-' + [guid]::NewGuid().ToString('N'))
$package = Join-Path $stage 'package'
New-Item -ItemType Directory -Path $package -Force | Out-Null
try {
    if ($provider -eq 'codex') {
        $cpu = if ($arch -eq 'AMD64') { 'x86_64' } else { 'aarch64' }
        $name = "codex-package-$cpu-pc-windows-msvc.tar.gz"
        $release = Invoke-RestMethod -Uri 'https://api.github.com/repos/openai/codex/releases/latest' -TimeoutSec 30
        $asset = $release.assets | Where-Object name -eq $name | Select-Object -First 1
        if ($asset.digest -notmatch '^sha256:([0-9a-fA-F]{64})$' -or
            $asset.browser_download_url -notmatch '^https://github\.com/openai/codex/releases/download/rust-v[\w.\-]+/codex-package-[\w.\-]+\.tar\.gz$') {
            throw 'Codex release metadata could not be verified.'
        }
        $digest = $asset.digest.Substring(7)
        $archive = Join-Path $stage $name
        Invoke-WebRequest -UseBasicParsing -Uri $asset.browser_download_url -OutFile $archive -TimeoutSec 300
        if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $digest) { throw 'Codex package checksum mismatch.' }
        & (Join-Path ([Environment]::SystemDirectory) 'tar.exe') -xzf $archive -C $package
        if ($LASTEXITCODE -ne 0) { throw 'Could not unpack the Codex CLI.' }
    } else {
        $cpu = if ($arch -eq 'AMD64') { 'amd64' } else { 'arm64' }
        $manifest = Invoke-RestMethod -Uri "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/windows_$cpu.json" -TimeoutSec 30
        if ($manifest.sha512 -notmatch '^[0-9a-fA-F]{128}$' -or
            $manifest.url -notmatch '^https://storage\.googleapis\.com/antigravity-public/antigravity-cli/') {
            throw 'Antigravity release metadata could not be verified.'
        }
        $exe = Join-Path $package $relative
        Invoke-WebRequest -UseBasicParsing -Uri $manifest.url -OutFile $exe -TimeoutSec 300
        if ((Get-FileHash -LiteralPath $exe -Algorithm SHA512).Hash -ne $manifest.sha512) { throw 'Antigravity binary checksum mismatch.' }
    }
    if (!(Test-Path -LiteralPath (Join-Path $package $relative) -PathType Leaf)) { throw 'CLI executable is missing from the release.' }
    [IO.Directory]::Move($package, $destination)
} finally {
    $resolvedStage = (Resolve-Path -LiteralPath $stage).Path
    $resolvedRuntime = (Resolve-Path -LiteralPath $runtime).Path
    if ((Split-Path -Parent $resolvedStage) -eq $resolvedRuntime -and (Split-Path -Leaf $resolvedStage) -match '^setup-[0-9a-f]{32}$') {
        Remove-Item -LiteralPath $resolvedStage -Recurse -Force
    }
}
