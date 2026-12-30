# Windows / Docker front end. Mount only the explicit inputs and a fresh output.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Image,
    [Parameter(Mandatory)][ValidatePattern('^[0-9A-Fa-f]{64}$')][string]$Sha256,
    [Parameter(Mandatory)][ValidatePattern('^[a-zA-Z0-9][a-zA-Z0-9._:/@-]*$')][string]$Container,
    [Parameter(Mandatory)][string]$Output,
    [string]$App,
    [string]$PublicKey,
    [switch]$Interactive
)
$ErrorActionPreference = 'Stop'
if ([bool]$App -ne [bool]$PublicKey) { throw 'Supply both -App and -PublicKey.' }
if (Test-Path -LiteralPath $Output) { throw 'Choose a new results directory.' }

function Get-LabMount([string]$Source, [string]$Destination) {
    $file = Get-Item -LiteralPath $Source
    if ($file.PSIsContainer -or $file.FullName.Contains(',')) { throw "Expected a file without commas in its path: $Source" }
    "type=bind,source=$($file.FullName),target=$Destination,readonly"
}
$run = @('run', '--rm', '--pull=never', '--network', 'none',
    '--mount', (Get-LabMount (Join-Path $PSScriptRoot 'qemu-lab.py') '/lab.py'),
    '--mount', (Get-LabMount $Image '/disk.raw.gz'))
$command = @('python3', '-Bu', '/lab.py', '--image', '/disk.raw.gz', '--sha256', $Sha256,
    '--output', '/out/session', '--headless')
if ($Interactive) { $run += '-i' }
if ($App) {
    if ($App -notmatch '\.(osapp|app)$' -or $PublicKey -notmatch '\.osakey$' -or
        (Get-Item -LiteralPath $PublicKey).Length -ne 32) { throw 'Expected an app and a public .osakey file.' }
    $run += @('--mount', (Get-LabMount $App '/program.osapp'),
        '--mount', (Get-LabMount $PublicKey '/publisher.osakey'))
    $command += @('--app', '/program.osapp', '--public-key', '/publisher.osakey')
}
if ($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output).Contains(',')) {
    throw 'Choose a results directory without commas in its path.'
}
$results = New-Item -ItemType Directory -Path $Output
$run += @('--mount', "type=bind,source=$($results.FullName),target=/out", $Container)
& docker @run @command
if ($LASTEXITCODE) { throw "Lab exited with code $LASTEXITCODE." }
