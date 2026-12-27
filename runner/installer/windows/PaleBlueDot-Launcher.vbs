Set shell = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")
root = fso.GetParentFolderName(WScript.ScriptFullName)
shell.CurrentDirectory = root
shell.Environment("PROCESS")("PBD_INSTALLED") = "1"
shell.Environment("PROCESS")("PBD_NO_OPEN") = "0"
shell.Environment("PROCESS")("PBD_DASHBOARD_DIR") = root & "\public"
runnerExe = root & "\pale-blue-dot-rs.exe"
If Not fso.FileExists(runnerExe) Then
  MsgBox "Bundled pale-blue-dot-rs.exe is missing: " & runnerExe, 16, "Pale Blue Dot"
  WScript.Quit 1
End If
shell.Run """" & runnerExe & """ run --port 4180 --host 127.0.0.1", 0, False
