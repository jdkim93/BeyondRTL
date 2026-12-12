# Install only in the current user's SiliconWorks tool directory.
param([string]$Python = 'python')
$ErrorActionPreference = 'Stop'
$root = Join-Path $env:LOCALAPPDATA 'SiliconWorks/tools/slang'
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
Write-Output 'SiliconWorks RTL tools ready.'
