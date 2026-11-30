Lumisound on Discord (Linux)
============================

Shows what you're playing in Lumisound on your Discord profile.

Setup
-----
1. Extract the zip and open a terminal in that folder.
2. Run:  ./lumisound-discord-rpc setup
3. On your phone, open Lumisound > Settings > Discord on your computer, tap
   "Get a setup code" and type the 8-character code into the terminal.

It installs itself to ~/.local/bin and runs as a systemd user service that
starts with your session:
  systemctl --user status lumisound-discord-rpc
  journalctl --user -u lumisound-discord-rpc -f
No systemd? Use  ./lumisound-discord-rpc install --config-only  and start
lumisound-discord-rpc however your system runs programs at login.

Needs the Discord desktop app (also works with the Flatpak/Snap builds).
Uninstall:  lumisound-discord-rpc uninstall
