param([Parameter(Mandatory)][string]$Version)

$ErrorActionPreference = 'Stop'
$sections = (Get-Content CHANGELOG.md -Encoding UTF8 -Raw) -split '(?m)^## '
$entries = @($sections | Where-Object { $_.StartsWith("[$Version] - ") })
if ($entries.Count -ne 1) { throw "Expected one CHANGELOG.md entry for $Version" }
$notes = ($entries[0] -split "\n", 2)[1].Trim()
if (!$notes) { throw "Empty release notes for $Version" }
$notes
