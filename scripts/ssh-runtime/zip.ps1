param(
  [ValidateSet('create', 'extract')][string]$Operation,
  [string]$Source,
  [string]$Destination
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
if ($Operation -eq 'create') {
  [System.IO.Compression.ZipFile]::CreateFromDirectory(
    $Source,
    $Destination,
    [System.IO.Compression.CompressionLevel]::Optimal,
    $true
  )
} else {
  [System.IO.Compression.ZipFile]::ExtractToDirectory($Source, $Destination)
}
