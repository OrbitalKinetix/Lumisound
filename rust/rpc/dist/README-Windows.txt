Lumisound on Discord (Windows)
==============================

Shows what you're playing in Lumisound on your Discord profile
("Listening to ..."), with the song, artist, cover and time.

Setup (about a minute)
----------------------
1. Right-click the zip > "Extract All...", then open the extracted folder.
   (Running it from inside the zip works too.)
2. Double-click  lumisound-discord-rpc.exe
   If Windows says "Windows protected your PC", click "More info" > "Run anyway".
3. On your phone, open Lumisound > Settings > Discord on your computer and
   tap "Get a setup code". Type the 8-character code into the window and
   press Enter.
4. Done. The window tells you when it's set up; press Enter to close it.

It installs itself to  %LOCALAPPDATA%\Programs\Lumisound RPC  and starts on
its own every time you sign in to Windows (no window, nothing to keep open).
You can delete the zip and the extracted folder afterwards.

Needs: the Discord desktop app running, with
Discord Settings > Activity Privacy > "Share your detected activities" on.

Uninstall: open a Command Prompt in the install folder and run
  lumisound-discord-rpc.exe uninstall
Log file: %APPDATA%\lumisound-discord-rpc\rpc.log
