# Monopoly 3D - Test Instructions

## Current Version Status
The game is now building successfully with the base version.

## To Test the Start Menu:

```bash
cd /media/nvmedisk/AI_Downloads/monopoly3d
./target/release/monopoly3d
```

## Start Menu Controls:

### Keyboard:
- **UP/DOWN arrows**: Navigate between players (0-3)
- **LEFT/RIGHT arrows**: Toggle between Human and AI
- **2/3/4 keys**: Set player count (2, 3, or 4 players)
- **ENTER**: Start the game

### What You Should See:
1. A rotating 3D Monopoly board in the background
2. A menu overlay showing:
   - Player count selection (2, 3, 4)
   - Player type rows (Human or AI for each player)
   - Currently selected player highlighted

## Known Issues to Address:
1. Mouse clicks don't work in the menu (keyboard only)
2. Language selector not yet implemented
3. Mortgage system not yet implemented

## Next Steps:
- Fix the language selection order (US, NL, UK, DE)
- Add mouse click support to the start menu
- Implement the mortgage system
