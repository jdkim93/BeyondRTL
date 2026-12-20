# Install only in the current user's BeyondRTL tool directory.
param([string]$Python = 'python', [string]$NativeYosys)
$ErrorActionPreference = 'Stop'
$root = Join-Path $env:LOCALAPPDATA 'BeyondRTL/tools/slang'
$exe = Join-Path $root 'Scripts/python.exe'
if (-not (Test-Path -LiteralPath $exe)) {
    & $Python -m venv $root
    if ($LASTEXITCODE) { throw 'Creating the isolated RTL environment failed.' }
}
& $exe -m pip install --only-binary=:all: 'pyslang==12.2.0' 'yowasp-yosys==0.71.0.0.post1285'
if ($LASTEXITCODE) { throw 'RTL tool installation failed.' }
& $exe -c 'import pyslang; print("Slang", pyslang.__version__)'
if ($LASTEXITCODE) { throw 'Slang import failed.' }
$help = & (Join-Path $root 'Scripts/yowasp-yosys.exe') -Q -p 'help read_slang'
if ($LASTEXITCODE -or -not ($help -match 'keep-hierarchy')) { throw 'Yosys read_slang check failed.' }
if ($NativeYosys) {
    $native = (Resolve-Path -LiteralPath $NativeYosys).Path
    $help = & $native -Q -p 'help read_slang'
    if ($LASTEXITCODE -or -not ($help -match 'keep-hierarchy')) {
        $help = & $native -m slang -Q -p 'help read_slang'
        if ($LASTEXITCODE -or -not ($help -match 'keep-hierarchy')) { throw 'Native read_slang check failed.' }
    }
    $dir = New-Item -ItemType Directory -Force -Path (Join-Path $env:LOCALAPPDATA 'BeyondRTL/tools/yosys')
    Set-Content -LiteralPath (Join-Path $dir.FullName 'native-path.txt') -Value $native -Encoding UTF8
}
Write-Output 'BeyondRTL RTL tools ready.'
