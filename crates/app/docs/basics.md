# Code from zero

The language is called **C++**. You don't have to learn all of it. With the few things on this page you can already build a lot. This tab is about the language only, how it works in TotK comes in the green tab.

## Variables: boxes with a name

A **variable** remembers something. Think of a box with a label on it. You put a value in, and later you look at it or put in a new one.

{{demo variable}}

When you make a box, you say what kind of thing goes in:

| Kind | What fits in | Example |
| `int` | whole numbers | `int s_Count = 5;` |
| `float` | numbers with a point | `float s_Speed = 2.5f;` |
| `bool` | only yes or no | `bool s_Flying = true;` |
| `const char*` | text | `const char* s_Name = "Link";` |

- Every instruction ends with a **semicolon** `;`. It's like the period at the end of a sentence.
- Numbers with a point get an `f` at the end, and it's a point, not a comma.
- `=` means "put this into the box". It does not ask a question.
- The `s_` at the front is only a habit. It tells you this variable is kept between frames.

## if: only do it when

`if` means: do this only when something is true. Move the slider and see which part runs.

{{demo if}}

| Write | Meaning |
| `a == b` | is a the same as b? (two equal signs!) |
| `a != b` | is it something else? |
| `a < b`, `a > b` | smaller, bigger |
| `a <= b`, `a >= b` | smaller or the same, bigger or the same |
| `a && b` | both have to be true |
| `!a` | the opposite |

## Curly brackets: what belongs together

`{` and `}` are the covers of a book. Everything between them belongs together. For every `{` there has to be a `}`. The code between them is moved to the right, so you can see where it starts and ends.

## Functions: ready-made instructions

A **function** is a list of instructions with a name. You run it by writing its name and round brackets. Inside the brackets you tell it the details:

```cpp
game::RequestSpawn("Animal_Kokko_A", pos, rot);
```

This one means: spawn a Cucco, at this place, turned this way. The `game::` in front says the function comes from `game.hpp`.

## Comments: notes for humans

Everything after `//` is ignored. Use it to write down why you did something, or to switch a line off for a moment. **Ctrl+/** does that for the line you are in.

```cpp
// Link needs a head start
int s_Wait = 90;
```

## Find the mistake

Everybody makes the same mistakes, also people who have done this for years. Click the line that is wrong.

{{demo quiz}}
