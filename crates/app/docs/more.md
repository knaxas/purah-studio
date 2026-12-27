# Pointers, lists and loops

Four more things from C++. You need them as soon as you want to look inside the game. Still nothing about Zelda here, that comes in the green tab.

## Pointers: a note with an address

The memory of a computer is a very long street. Every house has a number, that's its **address**, and something lives in it. A **pointer** is a note with a house number on it. The note is not the house!

{{demo pointer}}

| Write | Say | Meaning |
| `int* note` | note is a pointer to an int | a note with the address of a number |
| `&hearts` | address of hearts | where does hearts live? |
| `*note` | what note points to | go to the house and look inside |
| `*note = 9` | what note points to becomes 9 | go to the house and put a 9 in |
| `nullptr` | nothing | the note is empty |

The star has two jobs. In `int* note` it makes a pointer, in `*note = 9` it follows one.

> warn: Following an empty note crashes the program. That's the most common crash there is. So always ask `if (note != nullptr)` first.

## Struct: several things in one bag

Things that belong together go into a `struct`. A place in the world needs three numbers:

```cpp
struct Vec3f { float x, y, z; };

Vec3f place;
place.x = 100;
place.y = 25.5f;
```

With the bag itself you use a point, `place.y`. With a pointer to a bag you use an arrow, `note->y`.

## Lists

An **array** is a row of boxes with one name. You pick a box with a number, and **counting starts at 0**.

```cpp
const char* s_Animals[] = { "Animal_Kokko_A", "Animal_Cow_A", "Animal_Insect_F" };
```

`s_Animals[0]` is the first one, `s_Animals[2]` the last. `s_Animals[3]` doesn't exist, and nobody warns you.

## Loops: do it again

`for` repeats something. Read it like this: start at 0, keep going while i is smaller than 3, add 1 each time.

```cpp
for (int i = 0; i < 3; i++) {
    Logging.Log("animal %d is %s", i, s_Animals[i]);
}
```

> warn: A loop that never ends freezes the game. Check that `i` really gets bigger.

## Hex: numbers with letters

Addresses are written in **hexadecimal**. It has 16 digits instead of 10, so after 9 come a, b, c, d, e and f. The `0x` in front only says "this is hex".

| Hex | Normal |
| `0x9` | 9 |
| `0xa` | 10 |
| `0x10` | 16 |
| `0x220` | 544 |

You don't have to convert them in your head. C++ takes both, and `0x10 + 1` is simply 17.
