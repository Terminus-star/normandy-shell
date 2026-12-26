# Handoff: rename sys-ally -> normandy-shell (written 2026-11-19 by the previous session)

The owner chose **normandy-shell** as the project's name (the bar component becomes **normandy-panel**, so the two
names don't clash): the ship that served both the Systems Alliance and Cerberus, so it
covers the Citadel (Alliance) and Omega (Cerberus) presets. The previous rename (mass-effect* -> sys-ally*, identity
only) was done by a Sonnet subagent; its full report and checklist are summarised in docs/learning-notes.md (the
entry after follow-up 46) and docs/safe-to-delete.md ("2026-11-19 (rename ...)").

## State when this was written
- The owner moved the folder ~/Projects/mass-effect-hud -> ~/Projects/sys-ally, and is now moving it to
  ~/Projects/normandy-shell (see "Owner's steps" below). Claude memory: ~/.claude/projects/-home-$USER-Projects-sys-ally
  (moved by the owner; the old -mass-effect-hud folder was re-created by the previous session's transcript only).
- Programs: sys-ally-hud and sys-ally-tabbar were still running from the OLD path (~/Projects/mass-effect-hud,
  which no longer exists); sys-ally-shell was not running. Binaries embed CARGO_MANIFEST_DIR paths (Slider font, the tab
  bar's KWin script), so everything must be REBUILT after the folder move before restarting.
- None of the "step 3" path fixes were run except the systemd units' sed (they now say /Projects/sys-ally).
- systemd units are NOT installed yet (systemd/README.md).

## To do in the new session (delegate the bulk to a Sonnet subagent, per the owner's preference)
1. Rename identity sys-ally* -> normandy*, same scope and exclusions as the sys-ally rename. Names:
   - project / folder / repo / memory: normandy-shell
   - packages/binaries: sys-ally-hud -> normandy-hud, sys-ally-shell -> normandy-PANEL (the bar), sys-ally-tabbar ->
     normandy-tabbar, sys-ally-host -> normandy-host, sys-ally-common -> normandy-common (lib names normandy_*);
     the folder shell/ -> panel/ (mv, update workspace members and path dependencies)
   - ids: io.github.terminus_star.SysAllyHud / SysAllyHudService -> io.github.terminus_star.NormandyHud / NormandyHudService;
     io.github.terminus_star.SysAllyShell / SysAllyShellService -> io.github.terminus_star.NormandyPanel / NormandyPanelService (object path
     /io/github/terminus_star/NormandyPanel/Windows, iface io.github.terminus_star.NormandyPanel.Windows); io.github.terminus_star.SysAllyTabbar* ->
     io.github.terminus_star.NormandyTabbar*; KWin plugin names and watch.js accordingly
   - Rust types/consts that say "Shell" for the bar (ShellModule, ShellBar, ...) may become Panel* for clarity
   - CSS classes / layer-shell namespaces sys-ally* -> normandy* (the bar's: normandy-panel*); window titles
     "Sys-Ally ..." -> "Normandy ..."; KDE shortcut component sys-ally-hud -> normandy-hud
   - config folder ~/.config/sys-ally -> ~/.config/normandy-shell with the same one-time copy migration (extend
     migrate_legacy_config to try ~/.config/sys-ally, then ~/.config/mass-effect-hud)
   - toggle scripts (normandy-hud-toggle.sh, panel/normandy-panel-toggle.sh, tab-indicator/normandy-tabbar-toggle.sh,
     host/normandy-host-toggle.sh), systemd units normandy-hud/-panel/-tabbar/-host.service + normandy-standalone.target
     and systemd/README.md, desktop files (start menu entry "Normandy Panel (testing)"),
     assets/mpv/sys-ally.lua -> normandy-shell.lua; the host's `bar-toggle` action may become `panel-toggle`
   Keep the wrapper scripts at the OLD autostart paths (mass-effect-hud-toggle.sh, tab-indicator/wm-tab-indicator-toggle.sh)
   pointing at the new scripts. Don't rename game references, theme names (MassEffectCitadel/Omega etc.), CraftAnything/,
   SDDM/. Don't rewrite old learning-notes entries.
2. Fix every absolute path to ~/Projects/normandy-shell (in the project: desktop files, READMEs,
   tab-indicator/hypr/hy3-skin.lua, scripts/check-worktrees.sh, systemd units; outside, the owner asked for these menu /
   autostart entries earlier: ~/.local/share/applications/sys-ally-shell.desktop -> normandy-panel.desktop,
   ~/.config/autostart/mass-effect-hud.desktop and wm-tab-indicator.desktop). Ask before editing outside the project.
3. `cargo build --release --workspace`, `cargo test --release --workspace` (common 8, hud 132 + 12 ignored, shell 4 + 1
   ignored, tabbar 8).
4. Stop the old programs by name (`pkill -f "release/sys-ally-hud$"` etc.; the toggle scripts can't find copies started
   from the old path), wait, start the new ones with the new toggle scripts; check `busctl --user list | grep Normandy`
   and the KWin script loaded under the new plugin name.
5. Then continue with the agreed next step: the control command (`normandy status`, `normandy mode
   standalone|host|toggle`, `normandy start|stop|restart <hud|panel|tabbar>`, systemd when installed, direct otherwise)
   plus a "Switch desktop mode" menu entry; later a ratatui + crossterm settings TUI (approved in principle).

## Owner's steps (before starting the new session)
Close Claude Code, then, one per line:
```
mv ~/Projects/sys-ally ~/Projects/normandy-shell
mv ~/.claude/projects/-home-$USER-Projects-sys-ally ~/.claude/projects/-home-$USER-Projects-normandy-shell
cd ~/Projects/normandy-shell
claude
```
and ask: "continue from docs/handoff-normandy.md". Also rename the Gitea repo to `normandy-shell` (web UI: repo Settings ->
Repository name) and then `git remote set-url gitea ssh://git@server-humus:222/Terminustar/normandy-shell.git`.
Steps 1-4 done (2026-11-19), see learning notes
