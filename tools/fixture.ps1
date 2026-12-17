# Test window for `fathom bench`: a WinForms form that logs what it receives to $env:FATHOM_FIXTURE_LOG.
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$log = $env:FATHOM_FIXTURE_LOG
Set-Content $log "fixture started" 
function L($m){ Add-Content $log ("{0:HH:mm:ss.fff} {1}" -f (Get-Date), $m) }
$f = New-Object Windows.Forms.Form
$f.Text = "FathomFixture"; $f.StartPosition = "Manual"; $f.Location = "200,150"; $f.Size = "760,700"; $f.KeyPreview = $true
$tb = New-Object Windows.Forms.TextBox; $tb.Multiline=$true; $tb.Location="10,10"; $tb.Size="720,60"; $tb.Name="tbInput"; $tb.AccessibleName="Input box"
$f.Controls.Add($tb)
$x=10
foreach($n in "Save","Delete","Send message"){
  $b = New-Object Windows.Forms.Button; $b.Text=$n; $b.Location="$x,80"; $b.Size="120,30"
  $b.Add_Click(([scriptblock]::Create("L 'CLICK $n'")))
  $f.Controls.Add($b); $x+=130
}
$c = New-Object Windows.Forms.CheckBox; $c.Text="Enable feature"; $c.Location="10,120"; $c.Size="200,24"
$c.Add_CheckedChanged({ L ("CHECK " + $c.Checked) }); $f.Controls.Add($c)
$lb = New-Object Windows.Forms.ListBox; $lb.Location="10,150"; $lb.Size="300,300"; $lb.AccessibleName="Items list"
0..299 | % { [void]$lb.Items.Add("Item $_") }
$lb.Add_SelectedIndexChanged({ L ("SELECT " + $lb.SelectedItem) }); $f.Controls.Add($lb)
$p = New-Object Windows.Forms.Panel; $p.Location="330,150"; $p.Size="400,300"; $p.BackColor="LightSkyBlue"; $p.Name="pnlCanvas"
$p.Add_MouseDown({ L ("MOUSEDOWN " + $_.Button + " at " + $_.X + "," + $_.Y) })
$p.Add_MouseUp({ L ("MOUSEUP " + $_.Button + " at " + $_.X + "," + $_.Y) })
$p.Add_MouseClick({ L ("MOUSECLICK " + $_.Button + " clicks=" + $_.Clicks) })
$p.Add_MouseDoubleClick({ L ("MOUSEDOUBLECLICK " + $_.Button) })
$p.Add_MouseMove({ if ($_.Button -ne "None") { $script:mv++ ; if ($script:mv % 5 -eq 0) { L ("DRAGMOVE " + $_.X + "," + $_.Y) } } })
$f.Controls.Add($p)
$f.Add_KeyDown({ L ("KEYDOWN " + $_.KeyCode + " mods=" + $_.Modifiers) })
$f.Add_KeyUp({ L ("KEYUP " + $_.KeyCode) })
$f.Add_Shown({ L "SHOWN" })
[void]$f.ShowDialog()
L "closed"


