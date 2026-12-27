# How a code mod works

A mod is not a program that starts and ends. The game calls it, all the time. This page shows when.

## The game is a flip book

A video is a lot of pictures shown quickly one after another. A game is the same, only that it works out every picture right before you see it. One of these pictures is called a **frame**. Tears of the Kingdom makes about 30 of them per second.

For every frame the game does the same round: read the controller, move everything, draw the picture. Your mod gets a turn in every round. Here it is in slow motion:

{{demo loop}}

## Your three functions

A **function** is a piece of code with a name. The game calls yours, over and over:

| Function | When it runs | What it's for |
| `OnInput` | when the game reads the controller | react to buttons |
| `OnCalc` | once per frame, about 30 times a second | everything that happens: hearts, spawning, moving |
| `OnDraw` | when the picture is drawn | text and boxes on the screen |

This is why "every 5 seconds" becomes "every 150 frames" in code. 5 times 30 is 150. You will see this a lot.

> tip: Because OnCalc runs all the time, it has to be quick. "Wait 5 seconds" inside of it would freeze the game for 5 seconds. Count frames instead.

## The files in a mod

A new mod has a lot of files. You need very few of them. Everything here is in `code/source/program`:

| File | What's inside |
| `main.cpp` | your code goes here |
| `easy.hpp` | written by Easy mode, only there if you use it |
| `game.hpp` | find, spawn, move and delete things |
| `input.hpp` | the names of all buttons |
| `draw.hpp` | text and boxes |
| `totk.hpp` | addresses inside the game, don't change these |
| `setting.hpp` | the name of your mod |

Leave the `lib` folder alone. It makes all of this possible, but you never have to look at it.

{{do main | Open main.cpp of my mod}}

## From text to mod

When you press F5, this happens:

1. The **compiler** reads your code and turns it into a file for the Switch. If it doesn't understand something, it stops and tells you the line.
2. Code and changed game files are put together in the `dist` folder of your mod.
3. That folder is copied to the emulator.
