[CmdletBinding()]
param(
    [ValidatePattern('^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$')]
    [string]$Version,
    [switch]$Publish,
    [switch]$NonInteractive
)

$ErrorActionPreference = 'Stop'
function Invoke-ReleaseGit {
    $result = & git @args
    if ($LASTEXITCODE) { throw "Git failed: git $args" }
    $result
}

Push-Location $PSScriptRoot
try {
    if ((Invoke-ReleaseGit branch --show-current) -ne 'main') { throw 'Switch to main first.' }
    if (Invoke-ReleaseGit status --porcelain) { throw 'Commit or stash outstanding changes first.' }
    if ($Publish) {
        Invoke-ReleaseGit fetch --no-tags origin refs/heads/main:refs/remotes/origin/main
        git merge-base --is-ancestor origin/main HEAD
        if ($LASTEXITCODE) { throw 'Local main is behind or diverged. Reconcile with origin/main before releasing.' }
    }
    $head = Invoke-ReleaseGit rev-parse HEAD
    $manifest = [IO.File]::ReadAllText("$PSScriptRoot/Cargo.toml")
    $lock = [IO.File]::ReadAllText("$PSScriptRoot/Cargo.lock")
    $log = [IO.File]::ReadAllText("$PSScriptRoot/CHANGELOG.md")
    if ($manifest -notmatch '(?m)^version = "(\d+\.\d+\.\d+)"\r?$') { throw 'Missing package version.' }
    $current = $Matches[1]
    $section = [regex]::Match($log, '(?ms)^## Unreleased\r?\n(.*?)(?=^## |\z)')
    $notes = $section.Groups[1].Value.Trim()
    if (!$notes -or $notes -notmatch '(?m)^[^#\s]') { throw 'Add notes under ## Unreleased in CHANGELOG.md first.' }
    if (!$Version) {
        $v = [version]$current
        if ($notes -match '(?im)^### Breaking changes?\s*$|^[-*] BREAKING[ :]' ) {
            $Version = "$($v.Major + 1).0.0"
        } elseif ($notes -match '(?im)^### Added\s*$') {
            $Version = "$($v.Major).$($v.Minor + 1).0"
        } else {
            $Version = "$($v.Major).$($v.Minor).$($v.Build + 1)"
        }
    }
    if ([version]$Version -le [version]$current) { throw "Choose a version newer than $current." }
    $tag = "v$Version"
    if (Invoke-ReleaseGit tag --list $tag) { throw "$tag already exists locally." }
    $old = 'version = "' + $current + '"'
    $new = 'version = "' + $Version + '"'
    $package = [regex]::Match($lock, '(?m)^name = "pano360"\r?\n' + [regex]::Escape($old))
    if (!$package.Success) { throw 'Cargo.lock does not match Cargo.toml.' }
    $date = Get-Date -Format yyyy-MM-dd
    $files = [ordered]@{
        'Cargo.toml' = $manifest.Remove($manifest.IndexOf($old), $old.Length).Insert($manifest.IndexOf($old), $new)
        'Cargo.lock' = $lock.Replace($package.Value, $package.Value.Replace($old, $new))
        'CHANGELOG.md' = $log.Replace('## Unreleased', "## Unreleased`n`n## [$Version] - $date")
    }
    Write-Host "Release $current -> $tag on $(Invoke-ReleaseGit remote get-url --push origin)"
    Write-Host $notes
    if ($Publish) {
        if (Invoke-ReleaseGit ls-remote --tags origin "refs/tags/$tag") { throw "$tag already exists on origin." }
    }
    Write-Host 'Local commits ahead of origin/main:'
    Invoke-ReleaseGit log --oneline origin/main..HEAD
    if (!$Publish) {
        Write-Host 'Preview only. Use -Publish to check origin, test and publish.'
        return
    }
    if (!$NonInteractive -and (Read-Host "Type $tag to push main and publish") -cne $tag) { throw 'Cancelled.' }
    if ((Invoke-ReleaseGit rev-parse HEAD) -ne $head -or (Invoke-ReleaseGit status --porcelain)) {
        throw 'Working tree changed during preview. Start again.'
    }
    foreach ($file in $files.Keys) {
        [IO.File]::WriteAllText("$PSScriptRoot/$file", $files[$file], [Text.UTF8Encoding]::new($false))
    }
    $extracted = & ./.github/release-notes.ps1 -Version $Version
    if ($extracted -cne $notes) { throw 'Generated notes differ from the preview.' }
    cargo test --locked
    if ($LASTEXITCODE) { throw 'Tests failed. Release edits are uncommitted for review.' }
    Invoke-ReleaseGit commit -m "Release $Version" -- Cargo.toml Cargo.lock CHANGELOG.md
    Invoke-ReleaseGit tag -a $tag -m "Release $Version"
    Invoke-ReleaseGit push --atomic origin refs/heads/main "refs/tags/$tag"
    # Cargo keeps a full set of build files per version and never deletes old ones.
    cargo clean -p pano360 --profile dev
    if ($LASTEXITCODE) { Write-Warning 'Old debug build files were not removed. The release is not affected.' }
    Write-Host "Pushed $tag. Follow the build at https://github.com/marcus-at-localhost/panofixer/actions"
} finally {
    Pop-Location
}
