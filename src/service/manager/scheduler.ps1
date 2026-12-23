# Fixed script. All caller-supplied values are data in the child environment.
$ErrorActionPreference = 'Stop'
$scheduler = New-Object -ComObject Schedule.Service
$scheduler.Connect()
$folder = $scheduler.GetFolder('\')
$sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$name = 'Orchestrator-' + $sid
$action = $env:ORCH_TASK_ACTION
if ($action -eq 'probe') { exit 0 }

function Fingerprint($task) {
    if ($null -eq $task) { return '' }
    $sha = [Security.Cryptography.SHA256]::Create()
    $bytes = [Text.Encoding]::UTF8.GetBytes($task.Xml)
    return [BitConverter]::ToString($sha.ComputeHash($bytes)).Replace('-', '')
}

$job = $null
try {
    $job = $folder.GetTask($name)
} catch {
    # A missing job is expected on first install.
    if ($_.Exception.GetBaseException().HResult -ne -2147024894) { throw }
}
$hash = Fingerprint $job
if ($action -eq 'inspect') { Write-Output $hash; exit 0 }
if ($hash -ne [string]$env:ORCH_TASK_HASH) { throw 'Task was modified' }

switch ($action) {
    'start' {
        $null = $job.Run($null)
    }
    'remove' {
        $folder.DeleteTask($name, 0)
    }
    { $_ -in 'register','validate' } {
        $def = $scheduler.NewTask(0)
        $def.RegistrationInfo.Description = 'Orchestrator Backend'
        $def.Principal.UserId = $sid
        $def.Principal.LogonType = 3 # TASK_LOGON_INTERACTIVE_TOKEN
        $def.Principal.RunLevel = 0
        $trigger = $def.Triggers.Create(9) # TASK_TRIGGER_LOGON
        $trigger.UserId = $sid
        $exec = $def.Actions.Create(0)
        $exec.Path = $env:ORCH_TASK_EXE
        $exec.Arguments = 'serve --login'
        $settings = $def.Settings
        $settings.MultipleInstances = 2 # TASK_INSTANCES_IGNORE_NEW
        $settings.DisallowStartIfOnBatteries = $false
        $settings.StopIfGoingOnBatteries = $false
        $settings.ExecutionTimeLimit = 'PT0S'
        $settings.RestartInterval = 'PT1M'
        $settings.RestartCount = 3
        $settings.AllowDemandStart = $true
        $settings.Enabled = $true
        if ($action -eq 'validate') {
            # TASK_VALIDATE_ONLY checks the definition without saving it.
            $null = $folder.RegisterTaskDefinition($name, $def, 1, $sid, $null, 3, $null)
            exit 0
        }
        $flags = if ($null -eq $job) { 2 } else { 4 } # create or update, never upsert
        $saved = $folder.RegisterTaskDefinition($name, $def, $flags, $sid, $null, 3, $null)
        Fingerprint $saved
    }
    default { throw 'Invalid scheduler operation' }
}
