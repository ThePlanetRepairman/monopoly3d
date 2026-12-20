# Monopoly 3D - Pending Tasks

## Bug Reports (from your last message):

### 1. Language Selection Order Bug
**Issue:** When using keyboard to select language, the selection is out of order.

**Expected order:** US → NL → UK → DE → (back to US)

**Current status:** Language selector not yet implemented in current build.

**To fix:** Need to add language selection UI and implement proper Language enum with correct cycling order.

---

### 2. Mouse Click Not Working in Start Menu
**Issue:** Start menu selection using mouse is not working.

**Current status:** Only keyboard controls work in the start menu.

**To fix:** Need to implement mouse click detection in the minifb window and map clicks to menu selections.

---

## Previous Progress (from conversation history):

Based on the conversation, you had previously worked on:
- ✅ Adding mortgage system (press 'M')
- ✅ Adding language selector to start menu
- ✅ Light green board texture
- ✅ Token positioning improvements

These features were in the code but are not in the current clean build.

---

## How to Test Current Build:

```bash
cd /media/nvmedisk/AI_Downloads/monopoly3d
./target/release/monopoly3d
```

**Controls:**
- UP/DOWN: Navigate player rows
- LEFT/RIGHT: Toggle Human/AI
- 2/3/4: Set player count
- ENTER: Start game

**Known limitations in current build:**
- No mouse support
- No language selection
- No mortgage system
