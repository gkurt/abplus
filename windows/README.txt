AB+ for Windows

This version compiles, but nobody has run it yet. Expect that parts of it don't work.

Keep abp.exe and viewcore.dll in one folder. To have AB+ in "Open with", and the command abp:

    powershell -ExecutionPolicy Bypass -File register.ps1

It writes only to the settings of your own user. With -Remove it takes everything away again.
The program is not signed, so Windows can warn about it.

https://github.com/gkurt/abplus
