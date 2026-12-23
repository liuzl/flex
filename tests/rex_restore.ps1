#requires -Version 7.4
# From the repository root, after cargo build --locked --release -p flex.
# Only the child application loses access to rex.exe. No system network changes.
$ErrorActionPreference = 'Stop'
$dir = Join-Path $env:TEMP ('flex-restore-' + [guid]::NewGuid())
$profileDir = New-Item -ItemType Directory -Path "$dir\FlexSSH"
$file = "$profileDir\shrew.json"
$label = 'flex-restore-' + [guid]::NewGuid().ToString("N").Substring(0,8)
$rex = (Get-Command rex.exe -CommandType Application).Source
$proc = $null

function Start-TestFlex {
    $oldPath = $env:Path
    try {
        $env:Path = "$dir;$env:SystemRoot\System32;$env:SystemRoot"
        Start-Process -FilePath "$PWD\target\release\flex.exe" -WorkingDirectory $dir -ArgumentList 'rex-local://' -PassThru -WindowStyle Hidden -Environment @{ APPDATA = $dir }
    } finally {
        $env:Path = $oldPath
    }
}
function Stop-TestFlex {
    if ($proc -and !$proc.HasExited) {
        if (!$proc.CloseMainWindow() -or !$proc.WaitForExit(3000)) {
            $proc.Kill()
            $proc.WaitForExit()
        }
    }
}
function Read-TestPosition {
    (Get-Content $file -Raw | ConvertFrom-Json).settings.'flex.last_workspace'
}
function Wait-TestPosition($tab, $pane) {
    $end = [DateTime]::UtcNow.AddSeconds(40)
    do {
        if ($proc.HasExited) { throw 'Test app exited' }
        $saved = Read-TestPosition
        if ($saved.session -eq $id -and $saved.window -eq $tab -and $saved.pane -eq $pane) { return }
        Start-Sleep -Milliseconds 250
    } while ([DateTime]::UtcNow -lt $end)
    throw 'Timed out waiting for the expected saved position'
}

$id = rex --autostart=false new $label -- pwsh -NoProfile -Command 'Start-Sleep 180'
if ($id -notmatch '^session:[a-f0-9-]+$') { throw 'Could not create test session' }
try {
    rex window new -s $id second -- pwsh -NoProfile -Command 'Start-Sleep 180' | Out-Null
    rex split -s $id -- pwsh -NoProfile -Command 'Start-Sleep 180' | Out-Null
    $view = rex window ls -s $id --json | ConvertFrom-Json
    $first = $view.windows[0].window_id
    $second = $view.active_window_id
    $pane = $view.windows[1].focused_block_id
    if (!$first -or !$pane -or $first -eq $second) { throw 'Expected two tabs and a split' }
    @{
        servers = @(@{id='test'; name='test'; address='rex-local://'})
        settings = @{'flex.last_workspace'=@{server='test';session=$id;window=$second;pane='missing'}}
    } | ConvertTo-Json -Depth 6 | Set-Content $file

    $proc = Start-TestFlex
    Start-Sleep -Seconds 12
    if ($proc.HasExited -or (Read-TestPosition).pane -ne 'missing') { throw 'Offline startup failed' }
    $lock = [System.IO.File]::Open("$profileDir\shrew.lock",'OpenOrCreate','ReadWrite','None')
    try {
        Copy-Item -LiteralPath $rex -Destination "$dir\rex.exe"
        Start-Sleep -Seconds 12
        if ((Read-TestPosition).pane -ne 'missing') { throw 'Ignored profile lock' }
    } finally {
        $lock.Dispose()
    }
    Wait-TestPosition $second $pane

    # Simulate another client moving focus while the local window stays open.
    $other = rex block ls -s $id -w $second -q --short=false | Where-Object { $_ -ne $pane } | Select-Object -First 1
    if (!$other) { throw 'Missing sibling pane' }
    rex block focus -s $id -w $second $other | Out-Null
    Start-Sleep -Seconds 2
    if ((rex window ls -s $id --json | ConvertFrom-Json).windows[1].focused_block_id -ne $other) {
        throw 'Remote pane switch failed'
    }
    if ((Read-TestPosition).pane -ne $pane) { throw 'Remote focus redirected the local pane' }
    rex block focus -s $id -w $second $pane | Out-Null
    rex window focus -s $id $first | Out-Null
    Start-Sleep -Seconds 2
    if ((Read-TestPosition).window -ne $second) { throw 'Remote focus redirected the local tab' }
    Stop-TestFlex
    $proc = Start-TestFlex
    Wait-TestPosition $first $view.windows[0].focused_block_id
    $after = rex window ls -s $id --json | ConvertFrom-Json
    if ($after.active_window_id -ne $first -or $after.windows[1].focused_block_id -ne $pane -or $after.windows.Count -ne 2) {
        throw 'Startup changed the remote focus or layout'
    }
    Stop-TestFlex
    $config = Get-Content $file -Raw | ConvertFrom-Json
    $config.settings.'flex.last_workspace'.session = 'session:missing'
    $config | ConvertTo-Json -Depth 8 | Set-Content $file
    $proc = Start-TestFlex
    Start-Sleep -Seconds 5
    if ($proc.HasExited -or (Read-TestPosition).session -ne 'session:missing') {
        throw 'Missing session silently replaced'
    }
    'Recovered profile, retained local focus, followed Rex on restart, and refused a stale session.'
} finally {
    Stop-TestFlex
    rex --autostart=false session kill $id
    if ($LASTEXITCODE) { Write-Warning "Check test session $id" }
    Write-Output "Isolated profile: $profileDir"
    if (Test-Path -LiteralPath "$dir\rex.exe") { Remove-Item -LiteralPath "$dir\rex.exe" }
}
