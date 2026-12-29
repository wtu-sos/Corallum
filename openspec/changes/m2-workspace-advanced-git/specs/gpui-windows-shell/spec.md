## MODIFIED Requirements

### Requirement: Runnable Windows 11 GPUI and gpui-component desktop shell
`corallum-app` and `corallum-ui` SHALL build and launch on Windows 11 using `gpui` (DirectX 11 backend) and `gpui-component`, rendering a resizable desktop workbench with:
- A top header/tab bar (Workspace switcher, Repositories panel toggle, Repository Manager entry, Command Palette `Ctrl+P` trigger, Settings/i18n entry, open repository tabs, Fetch/Pull/Push/Refresh toolbar, external Reveal/Terminal actions, theme toggle, New Window);
- An optional collapsible left Workspace Repositories panel with live status badges;
- A resizable three-pane `RepoView` (left Branches/Tags/Stashes/Submodules/Remotes sidebar, center Commit Graph with filter bar / Working Tree Changes / Reflog switcher + in-progress operation banner, right Commit Details / Diff Inspector with Hunk & Line staging / File History / Blame / File Tree views);
- A modal Command Palette overlay and global keyboard shortcuts;
- A collapsible bottom Command Log drawer.

#### Scenario: Launching the application displays the Repository Manager or initial repository workbench
- **WHEN** the user starts `corallum.exe` on Windows 11 without arguments (or with a valid local repository path argument)
- **THEN** the window SHALL open cleanly using the GPUI DX11 renderer showing either the Repository Manager / Recent view (when no repo argument is given and no prior tabs exist) or the three-pane `RepoView` for the requested repository alongside the restored Workspace Repositories panel and configured language/theme, with no console window popups
