@echo off
rem A batch shim like npm's codex.cmd, so the smoke test also covers starting through cmd.exe.
node "%~dp0fake-agent.mjs" codex %*
