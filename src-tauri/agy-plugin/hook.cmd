@echo off
rem Orchestra hooks for Antigravity (installed from Orchestra, Settings > Add-ons).
rem Inert unless Orchestra opened this terminal: Orchestra sets these variables only on its own Antigravity
rem terminals, and they say which Orchestra (program and data folder) answers the hook.
if not "%ORCHESTRA_AGENT_HOOKS%"=="agy" exit /b 0
if not defined ORCHESTRA_AGENT_HOOK_EXE exit /b 0
if not defined ORCHESTRA_AGENT_HOOK_DIR exit /b 0
if not exist "%ORCHESTRA_AGENT_HOOK_EXE%" exit /b 0
"%ORCHESTRA_AGENT_HOOK_EXE%" --agent-hook agy %1 "%ORCHESTRA_AGENT_HOOK_DIR%"
exit /b 0
