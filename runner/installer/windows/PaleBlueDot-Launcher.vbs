Set shell = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")
root = fso.GetParentFolderName(WScript.ScriptFullName)
shell.CurrentDirectory = root
shell.Environment("PROCESS")("PBD_INSTALLED") = "1"
shell.Environment("PROCESS")("PBD_NO_OPEN") = "0"
nodeExe = root & "\runtime\node.exe"
If Not fso.FileExists(nodeExe) Then
  MsgBox "Bundled Node.js runtime is missing: " & nodeExe, 16, "Pale Blue Dot"
  WScript.Quit 1
End If
shell.Run """" & nodeExe & """ """ & root & "\src\index.js""", 0, False
