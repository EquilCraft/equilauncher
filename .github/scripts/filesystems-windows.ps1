# Runs the filesystems test on VHDs formatted FAT32 and ReFS, and on the
# system temp dir. Needs an elevated shell (diskpart). A file system that
# cannot be made, such as ReFS on an edition without it, is skipped by name.
$ErrorActionPreference = 'Stop'

$root = Join-Path $PSScriptRoot '..\..'
Set-Location $root

$work = Join-Path ([System.IO.Path]::GetTempPath()) ("equil-fs-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
$vhds = @()
$dirs = @()
$status = 1

function Invoke-Diskpart([string]$commands) {
    $file = Join-Path $work 'diskpart.txt'
    Set-Content -Path $file -Value $commands -Encoding ASCII
    $out = diskpart /s $file 2>&1 | Out-String
    return @{ Code = $LASTEXITCODE; Out = $out }
}

function Add-Vhd([string]$name, [string]$fs, [int]$mb) {
    $vhd = Join-Path $work "$name.vhd"
    $mnt = Join-Path $work $name
    New-Item -ItemType Directory -Path $mnt | Out-Null
    $commands = @"
create vdisk file="$vhd" maximum=$mb type=expandable
select vdisk file="$vhd"
attach vdisk
create partition primary
format fs=$fs quick label=EQUIL$name
assign mount="$mnt"
"@
    $result = Invoke-Diskpart $commands
    if ($result.Code -ne 0 -or $result.Out -match 'DiskPart has encountered an error|virtual disk service error') {
        Write-Host "skipped ${name}: diskpart could not make it"
        Invoke-Diskpart "select vdisk file=`"$vhd`"`ndetach vdisk" | Out-Null
        return
    }
    $script:vhds += $vhd
    $script:dirs += $mnt
}

try {
    Add-Vhd 'fat32' 'fat32' 512
    Add-Vhd 'refs' 'refs' 2048

    $env:EQUIL_FS_DIRS = (@([System.IO.Path]::GetTempPath().TrimEnd('\')) + $dirs) -join ';'
    Write-Host "EQUIL_FS_DIRS=$env:EQUIL_FS_DIRS"
    cargo test -p equil-core --test filesystems -- --nocapture
    $status = $LASTEXITCODE
}
finally {
    foreach ($vhd in $vhds) {
        Invoke-Diskpart "select vdisk file=`"$vhd`"`ndetach vdisk" | Out-Null
    }
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
exit $status
