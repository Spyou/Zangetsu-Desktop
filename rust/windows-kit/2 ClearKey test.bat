@echo off
start "" "%~dp0zangetsu-rust.exe" --minutes 1 --key 00112233445566778899aabbccddeeff:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa --key ffeeddccbbaa99887766554433221100:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb "%~dp0clips\two-keys\a.mpd"
