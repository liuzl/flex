# Run from the project root. Restrict the echo test to sessions created here.
param([Parameter(Mandatory)][string[]]$RexHost)
$ErrorActionPreference = 'Stop'
$oldEndpoint = $env:FLEX_IPC_ENDPOINT
$oldSession = $env:FLEX_IPC_SESSION
$oldEcho = $env:FLEX_IPC_ECHO
try {
    foreach ($name in $RexHost) {
        if ($name -notmatch '^[a-zA-Z0-9][a-zA-Z0-9_.-]*$') { throw 'Use an SSH alias' }
        $flags = @('--autostart=false')
        $label = 'flex-echo-' + [guid]::NewGuid().ToString('N').Substring(0,12)
        if ($name -eq $env:COMPUTERNAME) {
            $env:FLEX_IPC_ENDPOINT = 'rex-local://'
            $program = @('pwsh.exe','-NoProfile','-Command',('Write-Output "ready-'+$label+'"; Write-Output ("received-"+[Console]::ReadLine()); Start-Sleep 120'))
        } else {
            $env:FLEX_IPC_ENDPOINT = "ssh://$name"
            $flags += @('-S', $env:FLEX_IPC_ENDPOINT)
            $program = @('sh','-c',('echo ready-'+$label+'; read line; echo "received-$line"; sleep 120'))
        }
        $id = rex @flags new $label -- @program
        if ($LASTEXITCODE -ne 0 -or $id -notmatch '^session:[a-f0-9-]+$') { throw "Failed creating test on $name" }
        try {
            $env:FLEX_IPC_SESSION = $id
            $env:FLEX_IPC_ECHO = $label
            cargo test --release -p flex-engine --test rex_ssh -- --ignored --nocapture
            if ($LASTEXITCODE -ne 0) { throw "Test failed for $name" }
        } finally {
            rex @flags session kill $id
            if ($LASTEXITCODE -ne 0) { Write-Warning "Check $label on $name" }
        }
    }
} finally {
    $env:FLEX_IPC_ENDPOINT = $oldEndpoint
    $env:FLEX_IPC_SESSION = $oldSession
    $env:FLEX_IPC_ECHO = $oldEcho
}
