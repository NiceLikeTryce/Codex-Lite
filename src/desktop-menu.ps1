$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationTypes,UIAutomationClient,WindowsBase
$element = [Windows.Automation.AutomationElement]
$scope = [Windows.Automation.TreeScope]::Descendants
$toolbar = [Windows.Automation.PropertyCondition]::new($element::NameProperty, 'Chat toolbar')
$button = [Windows.Automation.PropertyCondition]::new($element::ControlTypeProperty, [Windows.Automation.ControlType]::Button)
$timer = [Diagnostics.Stopwatch]::StartNew()
while ($timer.Elapsed.TotalSeconds -lt 9) {
    Start-Sleep -Milliseconds 220
    foreach ($app in (Get-Process ChatGPT,Codex -ErrorAction SilentlyContinue | Where-Object MainWindowHandle -ne 0)) {
        try {
            $root = $element::FromHandle($app.MainWindowHandle)
            $bar = $root.FindFirst($scope, $toolbar)
            if (!$bar) { continue }
            foreach ($item in $bar.FindAll($scope, $button)) {
                $title = $item.Current.Name
                if (!$title -or $item.Current.ClassName -notlike '*text-conversation-title*') { continue }
                if ($title -cne $env:CODEX_LITE_MENU_TITLE -and !$title.StartsWith($env:CODEX_LITE_MENU_TITLE,[StringComparison]::Ordinal)) { continue }
                $pattern = $null
                if ($item.TryGetCurrentPattern([Windows.Automation.ExpandCollapsePattern]::Pattern,[ref]$pattern)) {
                    if ($pattern.Current.ExpandCollapseState -ne 'Expanded') { $pattern.Expand() }
                } else { $item.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke() }
                if ($env:CODEX_LITE_MENU_ACTION) {
                    $menuItem = [Windows.Automation.PropertyCondition]::new($element::ControlTypeProperty, [Windows.Automation.ControlType]::MenuItem)
                    for ($i=0; $i -lt 8; $i++) {
                        Start-Sleep -Milliseconds 120
                        $match = $root.FindAll($scope,$menuItem) | Where-Object {
                            !$_.Current.IsOffscreen -and $_.Current.IsEnabled -and $(if ($env:CODEX_LITE_MENU_ACTION -eq 'project') {
                                $_.Current.Name -eq 'Move to project'
                            } else { $_.Current.Name -match '^(Add|Edit) scheduled task' })
                        } | Select-Object -First 1
                        if ($match) {
                            if ($match.TryGetCurrentPattern([Windows.Automation.ExpandCollapsePattern]::Pattern,[ref]$pattern)) { $pattern.Expand() }
                            elseif ($match.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern,[ref]$pattern)) { $pattern.Invoke() }
                            break
                        }
                    }
                }
                exit 0
            }
        } catch { continue }
    }
}
exit 1
