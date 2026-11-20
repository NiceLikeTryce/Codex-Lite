$ErrorActionPreference='Stop'
[Console]::InputEncoding=New-Object System.Text.UTF8Encoding($false)
[Console]::OutputEncoding=New-Object System.Text.UTF8Encoding($false)
$request=[Console]::In.ReadToEnd()|ConvertFrom-Json
if ($request.id -notmatch '^[a-zA-Z0-9_-]{1,100}$'){throw 'Invalid chat ID'}
$svc=New-Object -ComObject Schedule.Service
$svc.Connect()
$root=$svc.GetFolder('\')
if($request.op -eq 'list'){
 $tasks=@(foreach($task in $root.GetTasks(0)){
  if($task.Name -notlike 'Codex Lite - *' -or $task.Definition.RegistrationInfo.Source -ne 'Codex Lite scheduler'){continue}
  try{$data=$task.Definition.RegistrationInfo.Description|ConvertFrom-Json}catch{continue}
  if(-not $data -or -not $data.status){continue}
  $data.status=if($task.Enabled){'Active'}else{'Paused'}
  [pscustomobject]@{id=$task.Name.Substring(13);data=$data}
 })
 ConvertTo-Json -InputObject $tasks -Depth 8 -Compress
 exit 0
}
$name='Codex Lite - '+$request.id
$current=$null
try{$current=$root.GetTask($name)}catch{if($_.Exception.HResult -ne -2147024894){throw}}
if ($current -and $current.Definition.RegistrationInfo.Source -ne 'Codex Lite scheduler'){throw 'A different task already uses this name'}
if($request.op -eq 'get'){
 if($current){
  $data=$current.Definition.RegistrationInfo.Description|ConvertFrom-Json
  $data.status=if($current.Enabled){'Active'}else{'Paused'}
  ConvertTo-Json -InputObject $data -Depth 8 -Compress
 }else{'null'}
 exit 0
}
if($request.op -eq 'toggle'){
 if(-not $current){throw 'This local task no longer exists'}
 $current.Enabled=[bool]$request.data.enabled
 'null'
 exit 0
}
if($request.op -eq 'delete'){if($current){$root.DeleteTask($name,0)};'null';exit 0}
if($request.op -ne 'save'){throw 'Unknown schedule action'}
$d=$svc.NewTask(0)
$d.RegistrationInfo.Source='Codex Lite scheduler'
$d.RegistrationInfo.Description=($request.data |ConvertTo-Json -Compress)
$d.Principal.UserId=[System.Security.Principal.WindowsIdentity]::GetCurrent().Name
$d.Principal.LogonType=3
$d.Principal.RunLevel=0
$d.Settings.MultipleInstances=2
$d.Settings.DisallowStartIfOnBatteries=$false
$d.Settings.StopIfGoingOnBatteries=$false
$d.Settings.StartWhenAvailable=$true
$d.Settings.ExecutionTimeLimit='PT0S'
$d.Settings.Enabled=($request.data.status -eq 'Active')
if($request.data.cadence -eq 'Weekdays'){
 $tr=$d.Triggers.Create(3)
 $tr.WeeksInterval=1
 $tr.DaysOfWeek=62
}else{
 $tr=$d.Triggers.Create(2)
 $tr.DaysInterval=1
}
$time=[DateTime]::ParseExact($request.data.time,'HH:mm',[Globalization.CultureInfo]::InvariantCulture)
$now=[DateTime]::Now
$start=$now.Date.Add($time.TimeOfDay)
if($request.data.cadence -eq 'Hourly'){
 while($start -le $now){$start=$start.AddHours(1)}
}elseif($start -le $now){
 $start=$start.AddDays(1)
}
if($request.data.cadence -eq 'Weekdays'){
 while($start.DayOfWeek -in @('Saturday','Sunday')){$start=$start.AddDays(1)}
}
$tr.StartBoundary=$start.ToString('yyyy-MM-ddTHH:mm:ss')
if($request.data.cadence -eq 'Hourly'){$tr.Repetition.Interval='PT1H';$tr.Repetition.Duration='P1D'}
$action=$d.Actions.Create(0);$action.Path=$request.exe;$action.Arguments='--scheduled '+$request.id+' --minimized'
$action.WorkingDirectory=$request.storage
$null=$root.RegisterTaskDefinition($name,$d,6,$d.Principal.UserId,$null,3)
'null'
