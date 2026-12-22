# NASM, with which builds given to people assemble the cryptography of the network program
# (`aws-lc-rs`) from its source. Gives the folder to put on the PATH. Build with
# AWS_LC_SYS_PREBUILT_NASM=0, so that a build that does not find it fails.
param([Parameter(Mandatory=$true)][string]$Destination)
$ErrorActionPreference='Stop'
$repo=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..')).TrimEnd('\')
. (Join-Path $PSScriptRoot 'paths.ps1')
$base=Assert-PackageOutput $Destination $repo
New-Item -ItemType Directory -Path $base -Force | Out-Null
$download=Join-Path $base 'nasm-3.02-win64.zip'
if(-not(Test-Path -LiteralPath $download)){
    Invoke-WebRequest -UseBasicParsing -Uri 'https://www.nasm.us/pub/nasm/releasebuilds/3.02/win64/nasm-3.02-win64.zip' -OutFile $download
}
if((Get-Item -LiteralPath $download -Force).Attributes -band [IO.FileAttributes]::ReparsePoint){throw 'Assembler download must be an ordinary file.'}
if((Get-FileHash -LiteralPath $download).Hash -ine '161d0bfaff53c2f9e9f3e69fd0672323ebabafd1268976a5cec11be92a19aee7'){throw 'Assembler download hash mismatch.'}
$directory=Join-Path $base 'nasm'
Assert-PlainPath $directory
$assembler=Join-Path $directory 'nasm-3.02\nasm.exe'
if(-not(Test-Path -LiteralPath $assembler)){Expand-Archive -LiteralPath $download -DestinationPath $directory}
if((Get-Item -LiteralPath $assembler -Force).Attributes -band [IO.FileAttributes]::ReparsePoint -or (Get-FileHash -LiteralPath $assembler).Hash -ine '04ec2385879f7e1c45dbe76c4020970555de48eeb97c23f59620ede061328f51'){throw 'Unexpected assembler payload.'}
Split-Path $assembler -Parent
