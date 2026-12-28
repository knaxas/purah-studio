# Your first mod

We make a mod where Link slowly loses hearts. You only click, no code.

## Try it here first

This is what the mod will do. Play with the two sliders and watch the hearts.

{{demo hearts}}

## Now for real

1. Click the button below. It opens **Easy mode**, the tab with ready-made functions.
2. Click **New mod for the Easy Mode**. If you already have a mod open that has code, skip this step.
3. Type a name, for example `Ouch`. Choose a folder where your mods should live. Click **Create**.
4. Find **Lose hearts over time** in the list and click the **+** next to it.
5. Set it to 5 seconds, so you don't have to wait long.
6. Also add **Show hearts as a number**. Then you see right away if it works. The number needs a font that you have to add once, see the end of {{link trouble}}. Without it, just watch Link's hearts.
7. Press **F5**. The mod gets built and copied to your emulator.
8. Start the game with version 1.0.0, 1.1.0, 1.1.1, 1.2.0 or 1.2.1 and load a save.

{{do easy | Open Easy mode}}

## What should happen

Every five seconds Link loses a heart. If you added the font, a pink number in the top left of the screen counts down with it. It stops at 0.25, so this mod alone never kills Link. Nothing happens while you are in a menu or a cutscene.

> tip: You changed the mod while the game was running? Press F5 again and restart the game. Mods are only loaded when the game starts.

## It didn't work?

Look at the **Output** tab at the bottom. If the last line says "Done", the mod was built and the problem is somewhere else. Go to {{link trouble}}.

## What just happened?

Easy mode wrote a small piece of code for you. Click **Show the code** in Easy mode to see it. You don't have to understand it yet, but it's the same thing you would write yourself later.
