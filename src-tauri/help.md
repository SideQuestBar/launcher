# Help

## Controls

| Button / Key | Action |
|---|---|
| **Left / Right** | Browse games |
| **Up / Down** | Scroll the description |
| **LB / RB** or **Tab** | Switch category |
| **A** or **Enter** | Launch game |
| **X** or **Space** | Open the screenshot viewer |
| **Y** or **Escape** | Open this help window (shortcut) |
| **Start** | Open the menu |
| **Guide** (in-game) | Open the in-game menu while a game is running. On a controller without a Guide button: **Start** |
| **B** | Back / Close |

## Menu

Press **Start** from the launcher to open the menu. Depending on your `ui.*` config, you'll see:

- **Settings** - Language, system volume, and controller vibration toggle.
- **Help** - View this file. Edit `help.md` in the app data folder to customise it. (You can also press **Y** from the launcher to jump straight here.)
- **About** - Information about the launcher.
- **Restart launcher** - Relaunch the SideLauncher process (handy after editing config).
- **Restart** - Reboot the machine.
- **Shutdown** - Power off the machine.

## In-game menu

Press **Guide** (or **Start** on a controller without a Guide button) while a game is running. Items shown depend on `ui.inGameMenu.*`:

- **Resume game** - Dismiss the menu and unfreeze the game.
- **Restart game** - Close the game and start it again the same way. Only for challenges and other launch options that allow it.
- **Settings** - Same Settings as above, available without quitting.
- **Help** - Per-game help if the game ships one, otherwise this file.
- **About game** - Title, players, year, playtime, full description.
- **Exit game** - Stop the running game and return to the carousel.
